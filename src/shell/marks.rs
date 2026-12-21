//! Shell integration marks in PTY output: OSC 133 (prompt/command
//! boundaries), OSC 633;E (command text, with nonce) and OSC 7 (cwd); also
//! the desktop notifications OSC 9 and OSC 777;notify (SPEC 14).
//!
//! [`MarkScanner`] runs on the `pty-reader` thread. It jumps between `ESC`
//! bytes with `memchr` and never copies the read buffer: only the payload of
//! a mark left open at the end of a read is kept (at most
//! [`MAX_MARK_BYTES`]). Every byte still goes to vte, which ignores these
//! OSCs, so the screen output does not change.

use std::path::PathBuf;

use memchr::{memchr, memchr2};

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;

/// Longest mark payload kept; a longer one is dropped.
pub const MAX_MARK_BYTES: usize = 8 * 1024;

/// A decoded shell integration mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    /// `OSC 133;A`: the prompt starts.
    PromptStart,
    /// `OSC 133;B`: the prompt ends and input starts.
    InputStart,
    /// `OSC 633;E`: command text, unescaped, with a verified nonce.
    CommandText(String),
    /// `OSC 133;C`: the command runs; its output starts.
    OutputStart,
    /// `OSC 133;D[;exit]`: the command ended.
    CommandEnd(Option<i32>),
    /// `OSC 7`: the cwd, from a local host.
    Cwd(PathBuf),
    /// `OSC 633;P;xlr8-boot`: the bootstrap of an SSH tab waits for the
    /// nonce (SPEC 36). Only from a remote scanner.
    Boot,
    /// `OSC 7` of an SSH tab: the path as the host wrote it.
    RemoteCwd { host: String, path: String },
    /// `OSC 9;<message>` or `OSC 777;notify;<title>;<body>`: a desktop
    /// notification (SPEC 14). Text without control characters, at most
    /// [`MAX_NOTIFY_CHARS`] characters each.
    Notify { title: Option<String>, body: String },
}

/// Longest notification title or body kept, in characters.
pub const MAX_NOTIFY_CHARS: usize = 200;

/// The OSC numbers the scanner decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Osc133,
    Osc633,
    Osc7,
    Osc9,
    Osc777,
}

/// Payload prefixes that select a [`Kind`]; other OSCs are skipped.
const PREFIXES: [(&[u8], Kind); 5] = [
    (b"133;", Kind::Osc133),
    (b"633;", Kind::Osc633),
    (b"7;", Kind::Osc7),
    (b"9;", Kind::Osc9),
    (b"777;", Kind::Osc777),
];

/// Longest prefix in [`PREFIXES`].
const PREFIX_MAX: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Outside any sequence.
    Ground,
    /// After `ESC`.
    Esc,
    /// After `ESC ]`, reading the OSC number.
    Prefix,
    /// Inside the payload of a mark.
    Body(Kind),
    /// `ESC` inside a mark payload: `\` ends it (ST), anything else aborts.
    BodyEsc(Kind),
}

pub struct MarkScanner {
    nonce: String,
    local_host: String,
    /// The session of an SSH profile: `OSC 7` of any host.
    remote: bool,
    /// Payload bytes of a mark left open by previous reads.
    partial: Vec<u8>,
    /// The open mark's payload passed [`MAX_MARK_BYTES`]: it is dropped.
    overflow: bool,
    state: State,
    prefix: [u8; PREFIX_MAX],
    prefix_len: usize,
}

impl MarkScanner {
    /// A scanner that accepts `633;E` only with `nonce` (none if empty) and
    /// `OSC 7` only from an empty host, `localhost` or `local_host`.
    pub fn new(nonce: String, local_host: String) -> Self {
        Self {
            nonce,
            local_host,
            remote: false,
            partial: Vec::new(),
            overflow: false,
            state: State::Ground,
            prefix: [0; PREFIX_MAX],
            prefix_len: 0,
        }
    }

    /// The scanner of an SSH session (SPEC 36).
    pub fn remote(mut self) -> Self {
        self.remote = true;
        self
    }

    /// Returns the offset of the byte after the terminator of the next
    /// recognized mark in `buf[from..]`, and the mark. `None` means the rest
    /// of `buf` holds no complete mark; an open one carries over to the next
    /// call, which must start a new read at `from == 0`.
    pub fn next(&mut self, buf: &[u8], from: usize) -> Option<(usize, Mark)> {
        let mut pos = from;
        // Payload of the open mark inside `buf`: `buf[body_start..body_end]`.
        let mut body_start = from;
        let mut body_end = from;
        while pos < buf.len() {
            match self.state {
                State::Ground => match memchr(ESC, &buf[pos..]) {
                    Some(i) => {
                        pos += i + 1;
                        self.state = State::Esc;
                    }
                    None => pos = buf.len(),
                },
                State::Esc => {
                    self.state = match buf[pos] {
                        b']' => {
                            self.prefix_len = 0;
                            State::Prefix
                        }
                        ESC => State::Esc,
                        _ => State::Ground,
                    };
                    pos += 1;
                }
                State::Prefix => {
                    let byte = buf[pos];
                    pos += 1;
                    self.state = self.prefix_byte(byte);
                    if let State::Body(_) = self.state {
                        body_start = pos;
                        body_end = pos;
                        self.partial.clear();
                        self.overflow = false;
                    }
                }
                State::Body(kind) => match memchr2(BEL, ESC, &buf[pos..]) {
                    Some(i) => {
                        let end = pos + i;
                        body_end = end;
                        pos = end + 1;
                        if buf[end] == BEL {
                            if let Some(mark) = self.finish(kind, &buf[body_start..end]) {
                                return Some((pos, mark));
                            }
                        } else {
                            self.state = State::BodyEsc(kind);
                        }
                    }
                    None => {
                        pos = buf.len();
                        body_end = pos;
                    }
                },
                State::BodyEsc(kind) => {
                    if buf[pos] == b'\\' {
                        pos += 1;
                        if let Some(mark) = self.finish(kind, &buf[body_start..body_end]) {
                            return Some((pos, mark));
                        }
                    } else {
                        // vte ends the OSC at this ESC and starts a new
                        // sequence with this byte: not a terminated mark.
                        self.partial.clear();
                        self.state = State::Esc;
                    }
                }
            }
        }
        if let State::Body(_) | State::BodyEsc(_) = self.state {
            self.keep(&buf[body_start..body_end]);
        }
        None
    }

    /// Next state after OSC number byte `byte`.
    fn prefix_byte(&mut self, byte: u8) -> State {
        if byte == ESC {
            return State::Esc;
        }
        if self.prefix_len == PREFIX_MAX {
            return State::Ground;
        }
        self.prefix[self.prefix_len] = byte;
        self.prefix_len += 1;
        let head = &self.prefix[..self.prefix_len];
        let mut open = false;
        for (prefix, kind) in PREFIXES {
            if head == prefix {
                return State::Body(kind);
            }
            open |= prefix.starts_with(head);
        }
        if open { State::Prefix } else { State::Ground }
    }

    /// Keeps the open mark's payload from this read, up to the limit.
    fn keep(&mut self, bytes: &[u8]) {
        if self.overflow {
            return;
        }
        if self.partial.len() + bytes.len() > MAX_MARK_BYTES {
            self.drop_oversized();
            return;
        }
        self.partial.extend_from_slice(bytes);
    }

    fn drop_oversized(&mut self) {
        log::debug!("shell mark longer than {MAX_MARK_BYTES} bytes dropped");
        self.overflow = true;
        self.partial = Vec::new();
    }

    /// The mark ended; `tail` is its payload in the current read.
    fn finish(&mut self, kind: Kind, tail: &[u8]) -> Option<Mark> {
        self.state = State::Ground;
        let mark = if self.overflow {
            None
        } else if self.partial.is_empty() {
            if tail.len() > MAX_MARK_BYTES {
                self.drop_oversized();
                None
            } else {
                self.decode(kind, tail)
            }
        } else if self.partial.len() + tail.len() > MAX_MARK_BYTES {
            self.drop_oversized();
            None
        } else {
            let mut payload = std::mem::take(&mut self.partial);
            payload.extend_from_slice(tail);
            let mark = self.decode(kind, &payload);
            // Reuse the allocation for the next split mark.
            payload.clear();
            self.partial = payload;
            mark
        };
        self.partial.clear();
        self.overflow = false;
        mark
    }

    fn decode(&self, kind: Kind, payload: &[u8]) -> Option<Mark> {
        match kind {
            Kind::Osc133 => decode_133(payload),
            Kind::Osc633 => self.decode_633(payload),
            Kind::Osc7 => self.decode_7(payload),
            Kind::Osc9 => decode_9(payload),
            Kind::Osc777 => decode_777(payload),
        }
    }

    /// `E;<escaped text>;<nonce>`; other 633 commands are ignored.
    fn decode_633(&self, payload: &[u8]) -> Option<Mark> {
        if self.remote && payload == crate::ssh::bootstrap::BOOT_PAYLOAD {
            return Some(Mark::Boot);
        }
        let rest = payload.strip_prefix(b"E;")?;
        let Some(split) = rest.iter().rposition(|&b| b == b';') else {
            log::debug!("OSC 633;E without nonce ignored");
            return None;
        };
        let (text, nonce) = (&rest[..split], &rest[split + 1..]);
        if self.nonce.is_empty() || nonce != self.nonce.as_bytes() {
            log::debug!("OSC 633;E with a wrong nonce ignored");
            return None;
        }
        Some(Mark::CommandText(unescape(text)?))
    }

    /// `file://<host>/<path>`, host checked against the local machine.
    fn decode_7(&self, payload: &[u8]) -> Option<Mark> {
        let url = std::str::from_utf8(payload).ok()?;
        let rest = url
            .get(..7)
            .filter(|scheme| scheme.eq_ignore_ascii_case("file://"))
            .map(|_| &url[7..])?;
        let slash = rest.find('/')?;
        let (host, path) = rest.split_at(slash);
        if self.remote {
            let path = String::from_utf8(percent_decode(path.as_bytes())?).ok()?;
            return Some(Mark::RemoteCwd {
                host: host.to_owned(),
                path,
            });
        }
        if !(host.is_empty()
            || host.eq_ignore_ascii_case("localhost")
            || host.eq_ignore_ascii_case(&self.local_host))
        {
            log::debug!("OSC 7 from remote host {host:?} ignored");
            return None;
        }
        let path = String::from_utf8(percent_decode(path.as_bytes())?).ok()?;
        Some(Mark::Cwd(file_url_path(&path, cfg!(windows))))
    }
}

/// `OSC 9;<message>` (iTerm2, Windows Terminal). ConEmu's subcommands
/// (digits then `;`, such as `9;4;1;50`, the progress bar) are not
/// notifications.
fn decode_9(payload: &[u8]) -> Option<Mark> {
    let digits = payload.iter().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && payload.get(digits) == Some(&b';') {
        return None;
    }
    let body = notify_text(payload)?;
    Some(Mark::Notify { title: None, body })
}

/// `OSC 777;notify;<title>;<body>` (urxvt); other 777 subcommands are
/// ignored. The body may hold `;`.
fn decode_777(payload: &[u8]) -> Option<Mark> {
    let rest = payload.strip_prefix(b"notify;")?;
    let (title, body) = match rest.iter().position(|&b| b == b';') {
        Some(i) => (&rest[..i], &rest[i + 1..]),
        None => (rest, &b""[..]),
    };
    let title = notify_text(title);
    let body = notify_text(body).unwrap_or_default();
    if title.is_none() && body.is_empty() {
        return None;
    }
    Some(Mark::Notify { title, body })
}

/// Notification text: no control characters, at most
/// [`MAX_NOTIFY_CHARS`]; `None` when nothing is left.
pub fn notify_text(bytes: &[u8]) -> Option<String> {
    let text: String = String::from_utf8_lossy(bytes)
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NOTIFY_CHARS)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// `A`, `B`, `C`, `D[;exit]`; extra `;key=value` fields are ignored.
fn decode_133(payload: &[u8]) -> Option<Mark> {
    let mut fields = payload.split(|&b| b == b';');
    let mark = match fields.next()? {
        b"A" => Mark::PromptStart,
        b"B" => Mark::InputStart,
        b"C" => Mark::OutputStart,
        b"D" => Mark::CommandEnd(
            fields
                .next()
                .and_then(|exit| std::str::from_utf8(exit).ok())
                .and_then(|exit| exit.parse().ok()),
        ),
        _ => return None,
    };
    Some(mark)
}

/// Undoes the VS Code escaping: `\\` → `\`, `\xHH` → byte.
fn unescape(text: &[u8]) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] != b'\\' {
            out.push(text[i]);
            i += 1;
            continue;
        }
        match text.get(i + 1) {
            Some(b'\\') => {
                out.push(b'\\');
                i += 2;
            }
            Some(b'x') => {
                let hex = text.get(i + 2..i + 4)?;
                out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
                i += 4;
            }
            _ => return None,
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// Decodes `%HH` escapes; `None` on a malformed one.
fn percent_decode(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

/// The URL path as a local path. On Windows `/C:/Users/x` → `C:\Users\x`.
fn file_url_path(path: &str, windows: bool) -> PathBuf {
    if windows {
        let bytes = path.as_bytes();
        let drive = bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':';
        if drive {
            let mut local = path[1..].replace('/', "\\");
            if local.len() == 2 {
                // `/C:` alone is the drive root.
                local.push('\\');
            }
            return PathBuf::from(local);
        }
        return PathBuf::from(path.replace('/', "\\"));
    }
    PathBuf::from(path)
}

/// This machine's host name, for the OSC 7 host check: `COMPUTERNAME` on
/// Windows, `gethostname` on Unix. Empty if unknown.
pub fn local_hostname() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMPUTERNAME").unwrap_or_default()
    }
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: the pointer and length describe `buf`, which outlives the
        // call; gethostname writes at most `buf.len()` bytes.
        let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
        if rc != 0 {
            return String::new();
        }
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..len]).into_owned()
    }
    #[cfg(not(any(windows, unix)))]
    {
        String::new()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const NONCE: &str = "0123456789abcdef";
    const HOST: &str = "MyBox";

    fn scanner() -> MarkScanner {
        MarkScanner::new(NONCE.to_owned(), HOST.to_owned())
    }

    /// VS Code escaping, as the shell scripts do it.
    pub(crate) fn escape(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                ';' => out.push_str("\\x3b"),
                c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
                c => out.push(c),
            }
        }
        out
    }

    /// All marks in `chunks` fed as consecutive reads.
    fn scan(scanner: &mut MarkScanner, chunks: &[&[u8]]) -> Vec<Mark> {
        let mut marks = Vec::new();
        for chunk in chunks {
            let mut from = 0;
            while let Some((end, mark)) = scanner.next(chunk, from) {
                assert!(end > from && end <= chunk.len());
                marks.push(mark);
                from = end;
            }
        }
        marks
    }

    fn scan_one(bytes: &[u8]) -> Vec<Mark> {
        scan(&mut scanner(), &[bytes])
    }

    fn notify(title: Option<&str>, body: &str) -> Mark {
        Mark::Notify {
            title: title.map(str::to_owned),
            body: body.to_owned(),
        }
    }

    #[test]
    fn remote_scanners_take_the_boot_marker_and_any_host() {
        let text = b"\x1b]633;P;xlr8-boot\x07\x1b]7;file://api/srv/a%20b\x07";
        assert!(scan_one(text).is_empty(), "a local session ignores both");
        assert_eq!(
            scan(&mut scanner().remote(), &[text]),
            [
                Mark::Boot,
                Mark::RemoteCwd {
                    host: "api".to_owned(),
                    path: "/srv/a b".to_owned()
                }
            ]
        );
    }

    #[test]
    fn osc_9_and_777_notifications() {
        assert_eq!(scan_one(b"\x1b]9;hola\x07"), [notify(None, "hola")]);
        assert_eq!(
            scan_one(b"\x1b]9;Build done; 3 warnings\x1b\\"),
            [notify(None, "Build done; 3 warnings")]
        );
        // A message that starts with a number but no subcommand.
        assert_eq!(
            scan_one(b"\x1b]9;12 tests passed\x07"),
            [notify(None, "12 tests passed")]
        );
        assert_eq!(
            scan_one("\x1b]777;notify;Título;Cuerpo\x07".as_bytes()),
            [notify(Some("Título"), "Cuerpo")]
        );
        assert_eq!(
            scan_one(b"\x1b]777;notify;Claude;Needs input; continue?\x07"),
            [notify(Some("Claude"), "Needs input; continue?")]
        );
        assert_eq!(
            scan_one(b"\x1b]777;notify;Only title\x07"),
            [notify(Some("Only title"), "")]
        );
    }

    #[test]
    fn notifications_that_are_not() {
        for bytes in [
            &b"\x1b]9;4;1;50\x07"[..], // ConEmu progress
            b"\x1b]9;4;0\x07",         // progress off
            b"\x1b]9;9;C:\\dev\x07",   // ConEmu cwd
            b"\x1b]9;\x07",            // empty
            b"\x1b]9;   \x07",         // blank
            b"\x1b]777;preexec\x07",   // other 777 subcommand
            b"\x1b]777;notify;;\x07",  // nothing in it
            b"\x1b]99;i=1;hello\x07",  // kitty (not supported)
        ] {
            assert!(scan_one(bytes).is_empty(), "{bytes:?}");
        }
    }

    #[test]
    fn notification_text_is_clean_and_bounded() {
        let long = "x".repeat(500);
        let marks = scan_one(format!("\x1b]9;a\tb{long}\x07").as_bytes());
        let [Mark::Notify { body, .. }] = marks.as_slice() else {
            panic!("{marks:?}");
        };
        assert!(body.starts_with("abx"));
        assert_eq!(body.chars().count(), MAX_NOTIFY_CHARS);
        // OSC 7 still works next to OSC 777.
        assert!(matches!(
            scan_one(b"\x1b]7;file:///tmp\x07")[0],
            Mark::Cwd(_)
        ));
    }

    /// `OSC <payload>` with BEL or with ST.
    fn osc(payload: &str, st: bool) -> Vec<u8> {
        let end = if st { "\x1b\\" } else { "\x07" };
        format!("\x1b]{payload}{end}").into_bytes()
    }

    fn all_kinds() -> Vec<(String, Mark)> {
        vec![
            ("133;A".to_owned(), Mark::PromptStart),
            ("133;B".to_owned(), Mark::InputStart),
            ("133;C".to_owned(), Mark::OutputStart),
            ("133;D".to_owned(), Mark::CommandEnd(None)),
            ("133;D;0".to_owned(), Mark::CommandEnd(Some(0))),
            ("133;D;130".to_owned(), Mark::CommandEnd(Some(130))),
            ("133;D;-1".to_owned(), Mark::CommandEnd(Some(-1))),
            ("133;A;cl=m;aid=7".to_owned(), Mark::PromptStart),
            (
                format!("633;E;{};{NONCE}", escape("echo a;b \\ c")),
                Mark::CommandText("echo a;b \\ c".to_owned()),
            ),
            (
                "7;file:///home/me/dev%20x".to_owned(),
                Mark::Cwd(file_url_path("/home/me/dev x", cfg!(windows))),
            ),
        ]
    }

    #[test]
    fn every_mark_with_bel_and_st() {
        for (payload, mark) in all_kinds() {
            for st in [false, true] {
                let mut bytes = b"out\r\n".to_vec();
                bytes.extend(osc(&payload, st));
                bytes.extend_from_slice(b"more");
                assert_eq!(
                    scan_one(&bytes),
                    std::slice::from_ref(&mark),
                    "{payload} st={st}"
                );
            }
        }
    }

    #[test]
    fn end_offset_is_after_the_terminator() {
        let bytes = b"ab\x1b]133;A\x07cd";
        assert_eq!(
            scanner().next(bytes, 0),
            Some((bytes.len() - 2, Mark::PromptStart))
        );
        let bytes = b"\x1b]133;B\x1b\\x";
        assert_eq!(
            scanner().next(bytes, 0),
            Some((bytes.len() - 1, Mark::InputStart))
        );
    }

    #[test]
    fn several_marks_in_one_read() {
        let mut bytes = Vec::new();
        bytes.extend(osc("133;A", false));
        bytes.extend_from_slice(b"PS> ");
        bytes.extend(osc("133;B", true));
        bytes.extend(osc(&format!("633;E;ls;{NONCE}"), false));
        bytes.extend(osc("133;C", false));
        bytes.extend_from_slice(b"file\r\n");
        bytes.extend(osc("133;D;0", false));
        assert_eq!(
            scan_one(&bytes),
            [
                Mark::PromptStart,
                Mark::InputStart,
                Mark::CommandText("ls".to_owned()),
                Mark::OutputStart,
                Mark::CommandEnd(Some(0)),
            ]
        );
    }

    #[test]
    fn mark_split_at_every_point() {
        for (payload, mark) in all_kinds() {
            for st in [false, true] {
                let mut bytes = b"x".to_vec();
                bytes.extend(osc(&payload, st));
                bytes.push(b'y');
                for split in 0..=bytes.len() {
                    let (a, b) = bytes.split_at(split);
                    assert_eq!(
                        scan(&mut scanner(), &[a, b]),
                        std::slice::from_ref(&mark),
                        "{payload} st={st} split={split}"
                    );
                }
            }
        }
    }

    #[test]
    fn mark_split_into_single_bytes() {
        let bytes = osc(&format!("633;E;git status;{NONCE}"), true);
        let chunks: Vec<&[u8]> = bytes.chunks(1).collect();
        assert_eq!(
            scan(&mut scanner(), &chunks),
            [Mark::CommandText("git status".to_owned())]
        );
    }

    #[test]
    fn oversized_mark_is_dropped() {
        let text = "a".repeat(MAX_MARK_BYTES);
        let bytes = osc(&format!("633;E;{text};{NONCE}"), false);
        assert!(scan_one(&bytes).is_empty());
        // Split across reads too.
        let (a, b) = bytes.split_at(100);
        let mut s = scanner();
        assert!(scan(&mut s, &[a, b]).is_empty());
        // The scanner recovers for the next mark.
        assert_eq!(scan(&mut s, &[&osc("133;A", false)]), [Mark::PromptStart]);
    }

    #[test]
    fn mark_at_the_size_limit_is_kept() {
        let text = "a".repeat(MAX_MARK_BYTES - "E;".len() - 1 - NONCE.len());
        let bytes = osc(&format!("633;E;{text};{NONCE}"), false);
        assert_eq!(scan_one(&bytes), [Mark::CommandText(text.clone())]);
        let (a, b) = bytes.split_at(4000);
        assert_eq!(scan(&mut scanner(), &[a, b]), [Mark::CommandText(text)]);
    }

    #[test]
    fn wrong_or_missing_nonce_is_ignored() {
        assert!(scan_one(&osc("633;E;rm -rf /;nonce-falso", false)).is_empty());
        assert!(scan_one(&osc("633;E;rm -rf /", false)).is_empty());
        assert!(scan_one(&osc(&format!("633;E;ls;{NONCE}x"), false)).is_empty());
        // Without a nonce of our own (classic mode) no text is accepted.
        let mut classic = MarkScanner::new(String::new(), HOST.to_owned());
        assert!(scan(&mut classic, &[&osc("633;E;ls;", false)]).is_empty());
    }

    #[test]
    fn other_633_commands_are_ignored() {
        assert!(scan_one(&osc("633;A", false)).is_empty());
        assert!(scan_one(&osc("633;P;Cwd=/tmp", false)).is_empty());
    }

    #[test]
    fn osc7_host_check() {
        let local = [
            "7;file:///tmp",
            "7;file://localhost/tmp",
            "7;file://LOCALHOST/tmp",
            "7;file://mybox/tmp",
        ];
        for payload in local {
            assert_eq!(
                scan_one(&osc(payload, false)),
                [Mark::Cwd(file_url_path("/tmp", cfg!(windows)))],
                "{payload}"
            );
        }
        assert!(scan_one(&osc("7;file://server.example/tmp", false)).is_empty());
        assert!(scan_one(&osc("7;http://mybox/tmp", false)).is_empty());
        assert!(scan_one(&osc("7;file://mybox", false)).is_empty());
        assert!(scan_one(&osc("7;file:///bad%zz", false)).is_empty());
    }

    #[test]
    fn file_url_paths() {
        assert_eq!(
            file_url_path("/C:/Users/me", true),
            PathBuf::from("C:\\Users\\me")
        );
        assert_eq!(file_url_path("/C:", true), PathBuf::from("C:\\"));
        assert_eq!(file_url_path("/home/me", false), PathBuf::from("/home/me"));
    }

    #[test]
    fn unknown_oscs_are_ignored() {
        let mut bytes = Vec::new();
        bytes.extend(osc("0;title 133;A", false));
        bytes.extend(osc("52;c;aGk=", true));
        bytes.extend(osc("1337;File=x", false));
        bytes.extend(osc("13;x", false));
        bytes.extend(osc("77;file:///tmp", false));
        bytes.extend(osc("133;Z", false));
        bytes.extend_from_slice(b"\x1b[31mred\x1b[0m");
        assert!(scan_one(&bytes).is_empty());
    }

    #[test]
    fn long_unknown_osc_does_not_hide_the_next_mark() {
        let mut bytes = osc(&format!("52;c;{}", "A".repeat(20_000)), false);
        bytes.extend(osc("133;A", false));
        assert_eq!(scan_one(&bytes), [Mark::PromptStart]);
    }

    #[test]
    fn esc_inside_a_mark_aborts_it() {
        // vte ends the OSC at the ESC; the CSI that follows is not a mark.
        let mut bytes = b"\x1b]133;A\x1b[0m".to_vec();
        bytes.extend(osc("133;B", false));
        assert_eq!(scan_one(&bytes), [Mark::InputStart]);
        // An aborting ESC that starts a new OSC.
        let bytes = b"\x1b]133;A\x1b]133;C\x07";
        assert_eq!(scan_one(bytes), [Mark::OutputStart]);
    }

    #[test]
    fn unescape_rules() {
        assert_eq!(unescape(b"a\\\\b\\x3bc\\x0a").as_deref(), Some("a\\b;c\n"));
        assert_eq!(unescape(b"caf\xc3\xa9").as_deref(), Some("café"));
        assert_eq!(unescape(b"bad\\q"), None);
        assert_eq!(unescape(b"bad\\x4"), None);
        assert_eq!(escape("a;b\\c\nd é"), "a\\x3bb\\\\c\\x0ad é");
    }

    #[test]
    fn local_hostname_is_known() {
        assert!(!local_hostname().is_empty());
    }
}
