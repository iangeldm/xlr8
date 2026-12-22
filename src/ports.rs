//! Browser preview (SPEC 14): local server URLs found in the output by the
//! reader thread, checked on the `port-probe` thread, and opened in the
//! system browser from the top bar's Browser button.
//!
//! Detection runs on every byte the reader gets, so it stays cheap: a
//! small state machine drops the escape sequences (Vite colors the port
//! inside the URL, so the raw bytes would not hold it) and copies plain
//! text by runs (`memchr`); a finished line is only parsed when it has a
//! `:` and one of the local hosts (`memmem`).

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use memchr::memmem;

use crate::event::TabId;

/// Live URLs kept per tab (the oldest goes).
pub const MAX_URLS_PER_TAB: usize = 16;
/// One connection attempt.
pub const PROBE_TIMEOUT: Duration = Duration::from_millis(300);
/// Attempts after the first one for a URL printed before its server listens.
pub const PROBE_RETRIES: u8 = 3;
pub const PROBE_RETRY_EVERY: Duration = Duration::from_millis(500);

/// Longest line kept; the rest of a longer line is dropped up to its `\n`.
pub const MAX_LINE: usize = 4 * 1024;

/// Hosts that mean "this machine". `0.0.0.0` and `[::]` (every interface)
/// open as `localhost`.
const HOSTS: [&[u8]; 5] = [b"localhost", b"127.0.0.1", b"0.0.0.0", b"[::1]", b"[::]"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Esc {
    Ground,
    /// After `ESC`.
    Escape,
    /// `ESC` followed by intermediates (`ESC ( B`).
    Intermediate,
    /// `ESC [` … final byte.
    Csi,
    /// `ESC ]` … `BEL` or `ESC \`.
    Osc,
    OscEnd,
    /// `ESC P`, `ESC X`, `ESC ^`, `ESC _` … `ESC \`.
    Str,
    StrEnd,
}

/// Strips escape sequences and splits the output into plain-text lines.
#[derive(Debug)]
pub struct PlainLineFilter {
    state: Esc,
    line: Vec<u8>,
    /// The current line passed [`MAX_LINE`]: dropped up to its `\n`.
    overflow: bool,
    /// The last bytes of the previous read, to find a host split between
    /// two reads.
    carry: [u8; CARRY],
    carry_len: usize,
}

/// Longest host in [`HOSTS`] minus one.
const CARRY: usize = 8;

impl Default for PlainLineFilter {
    fn default() -> Self {
        Self {
            state: Esc::Ground,
            line: Vec::with_capacity(256),
            overflow: false,
            carry: [0; CARRY],
            carry_len: 0,
        }
    }
}

/// Whether `bytes`, or `carry` joined to its start, holds a local host.
fn has_host(carry: &[u8], bytes: &[u8]) -> bool {
    let mut joint = [0u8; CARRY * 2];
    let head = bytes.len().min(CARRY);
    joint[..carry.len()].copy_from_slice(carry);
    joint[carry.len()..carry.len() + head].copy_from_slice(&bytes[..head]);
    let joint = &joint[..carry.len() + head];
    any_host(bytes) || any_host(joint)
}

/// Searchers for the hosts' distinctive parts, built once: `[::` stands for
/// both `[::1]` and `[::]`.
fn host_finders() -> &'static [memmem::Finder<'static>; 4] {
    static FINDERS: std::sync::OnceLock<[memmem::Finder<'static>; 4]> = std::sync::OnceLock::new();
    FINDERS.get_or_init(|| {
        [
            memmem::Finder::new(b"localhost"),
            memmem::Finder::new(b"127.0.0.1"),
            memmem::Finder::new(b"0.0.0.0"),
            memmem::Finder::new(b"[::"),
        ]
    })
}

/// Whether `bytes` may hold a local host.
fn any_host(bytes: &[u8]) -> bool {
    host_finders().iter().any(|f| f.find(bytes).is_some())
}

impl PlainLineFilter {
    /// Feeds output bytes; `on_line` gets every finished line (without its
    /// `\n` nor `\r`) that may hold a local host (the others may be
    /// skipped).
    ///
    /// Fast path: when no host is in this read (nor split with the previous
    /// one) nor in the open line, every line ending in this read is skipped
    /// without filtering it; only the text after its last `\n` is kept.
    /// That costs a few SIMD searches per read instead of a pass over every
    /// byte. A host broken by an escape sequence in the middle of the word
    /// (`local\e[1mhost`) is not seen there; servers color the port, not
    /// the host.
    pub fn feed(&mut self, bytes: &[u8], on_line: impl FnMut(&[u8])) {
        let carry = &self.carry[..self.carry_len];
        let skip = !has_host(carry, bytes) && !any_host(&self.line);
        let keep = bytes.len().min(CARRY);
        let mut tail = [0u8; CARRY];
        // The new carry: the end of `carry + bytes`.
        let total = self.carry_len + bytes.len();
        let from_carry = CARRY.saturating_sub(bytes.len()).min(self.carry_len);
        tail[..from_carry]
            .copy_from_slice(&self.carry[self.carry_len - from_carry..self.carry_len]);
        tail[from_carry..from_carry + keep].copy_from_slice(&bytes[bytes.len() - keep..]);
        self.carry = tail;
        self.carry_len = (from_carry + keep).min(total);
        if skip && let Some(last) = memchr::memrchr(b'\n', bytes) {
            self.state = Esc::Ground;
            self.line.clear();
            self.overflow = false;
            self.filter(&bytes[last + 1..], on_line);
            return;
        }
        self.filter(bytes, on_line);
    }

    pub(crate) fn filter(&mut self, bytes: &[u8], mut on_line: impl FnMut(&[u8])) {
        let mut i = 0;
        while i < bytes.len() {
            if self.state == Esc::Ground {
                let rest = &bytes[i..];
                match memchr::memchr3(0x1b, b'\n', b'\r', rest) {
                    Some(at) => {
                        self.push_text(&rest[..at]);
                        match rest[at] {
                            0x1b => self.state = Esc::Escape,
                            b'\n' => self.end_line(&mut on_line),
                            _ => {} // `\r`
                        }
                        i += at + 1;
                    }
                    None => {
                        self.push_text(rest);
                        return;
                    }
                }
                continue;
            }
            self.escape_byte(bytes[i]);
            i += 1;
        }
    }

    fn push_text(&mut self, text: &[u8]) {
        if self.overflow || text.is_empty() {
            return;
        }
        if self.line.len() + text.len() > MAX_LINE {
            self.overflow = true;
            self.line.clear();
            return;
        }
        self.line.extend_from_slice(text);
    }

    fn end_line(&mut self, on_line: &mut impl FnMut(&[u8])) {
        if !self.overflow && !self.line.is_empty() {
            on_line(&self.line);
        }
        self.line.clear();
        self.overflow = false;
    }

    fn escape_byte(&mut self, b: u8) {
        self.state = match self.state {
            Esc::Ground => Esc::Ground,
            Esc::Escape => match b {
                b'[' => Esc::Csi,
                b']' => Esc::Osc,
                b'P' | b'X' | b'^' | b'_' => Esc::Str,
                0x20..=0x2f => Esc::Intermediate,
                _ => Esc::Ground,
            },
            Esc::Intermediate => match b {
                0x20..=0x2f => Esc::Intermediate,
                _ => Esc::Ground,
            },
            Esc::Csi => match b {
                0x1b => Esc::Escape,
                0x40..=0x7e => Esc::Ground,
                // CAN / SUB abort the sequence.
                0x18 | 0x1a => Esc::Ground,
                _ => Esc::Csi,
            },
            Esc::Osc => match b {
                0x07 => Esc::Ground,
                0x1b => Esc::OscEnd,
                _ => Esc::Osc,
            },
            Esc::OscEnd | Esc::StrEnd if b == b'\\' => Esc::Ground,
            // `ESC` then something else: a new sequence starts.
            Esc::OscEnd | Esc::StrEnd => {
                self.state = Esc::Escape;
                return self.escape_byte(b);
            }
            Esc::Str => match b {
                0x1b => Esc::StrEnd,
                0x07 => Esc::Ground,
                _ => Esc::Str,
            },
        };
    }
}

/// The local server URLs in a plain-text line: the URL to open (`http`
/// when it had no scheme, `0.0.0.0` and `[::]` as `localhost`, without
/// trailing punctuation) and its port. A port without a host (`port 3000`)
/// does not count.
pub fn scan_line(line: &[u8]) -> Vec<(String, u16)> {
    let mut found: Vec<(String, u16)> = Vec::new();
    if memchr::memchr(b':', line).is_none() {
        return found;
    }
    for host in HOSTS {
        for at in memmem::find_iter(line, host) {
            if let Some((url, port)) = parse_at(line, at, host)
                && !found.iter().any(|(_, p)| *p == port)
            {
                found.push((url, port));
            }
        }
    }
    found
}

fn parse_at(line: &[u8], at: usize, host: &[u8]) -> Option<(String, u16)> {
    // An optional scheme right before the host.
    let before = &line[..at];
    let (scheme, start) = if before.ends_with(b"https://") {
        ("https", at - 8)
    } else if before.ends_with(b"http://") {
        ("http", at - 7)
    } else {
        ("http", at)
    };
    // Not part of a longer word or address (`1127.0.0.1`, `xlocalhost`).
    if start > 0 {
        let prev = line[start - 1];
        if prev.is_ascii_alphanumeric() || matches!(prev, b'.' | b'-' | b'_' | b'/' | b'@') {
            return None;
        }
    }
    let after = &line[at + host.len()..];
    let digits = after.strip_prefix(b":")?;
    let len = digits.iter().take_while(|b| b.is_ascii_digit()).count();
    if len == 0 || len > 5 {
        return None;
    }
    let port: u16 = std::str::from_utf8(&digits[..len]).ok()?.parse().ok()?;
    if port == 0 {
        return None;
    }
    let rest = &digits[len..];
    if rest.first().is_some_and(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let path_end = rest
        .iter()
        .position(|b| b.is_ascii_whitespace())
        .unwrap_or(rest.len());
    let path = std::str::from_utf8(&rest[..path_end]).unwrap_or("");
    let path = if path.starts_with('/') {
        crate::links::trim_url(path)
    } else {
        ""
    };
    let host = match host {
        b"0.0.0.0" | b"[::]" => "localhost",
        other => std::str::from_utf8(other).ok()?,
    };
    Some((format!("{scheme}://{host}:{port}{path}"), port))
}

/// Where a detected URL goes (the app wakes the event loop with it).
pub type OnUrl = Box<dyn Fn(TabId, String, u16) + Send>;

/// The reader's side of the detection: the filter and where URLs go.
pub struct PortScanner {
    filter: PlainLineFilter,
    tab: TabId,
    on_url: OnUrl,
    /// `browser.detect_ports`, applied while running.
    enabled: Arc<AtomicBool>,
}

impl PortScanner {
    pub fn new(tab: TabId, enabled: Arc<AtomicBool>, on_url: OnUrl) -> Self {
        Self {
            filter: PlainLineFilter::default(),
            tab,
            on_url,
            enabled,
        }
    }

    /// Feeds new output (after the shell marks were applied).
    pub fn feed(&mut self, bytes: &[u8]) {
        if !self.enabled.load(Ordering::Relaxed) {
            return;
        }
        let (tab, on_url) = (self.tab, &self.on_url);
        self.filter.feed(bytes, |line| {
            for (url, port) in scan_line(line) {
                on_url(tab, url, port);
            }
        });
    }
}

/// A detected URL of a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedUrl {
    /// Normalized, ready to open.
    pub url: String,
    pub port: u16,
    pub seen: Instant,
    pub state: PortState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortState {
    Checking { attempts: u8 },
    Listening,
}

/// The detected URLs of a tab, oldest first; not saved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabPorts {
    pub urls: Vec<DetectedUrl>,
}

impl TabPorts {
    /// `url` was printed: a new port is checked; a known one takes the new
    /// URL and becomes the most recent. Returns whether it must be probed.
    pub fn detected(&mut self, url: String, port: u16, now: Instant) -> bool {
        if let Some(i) = self.urls.iter().position(|u| u.port == port) {
            let mut known = self.urls.remove(i);
            known.url = url;
            known.seen = now;
            let probe = known.state != PortState::Listening;
            self.urls.push(known);
            return probe;
        }
        self.urls.push(DetectedUrl {
            url,
            port,
            seen: now,
            state: PortState::Checking { attempts: 0 },
        });
        if self.urls.len() > MAX_URLS_PER_TAB {
            self.urls.remove(0);
        }
        true
    }

    /// The probe of `port` answered: a port that does not listen goes.
    /// Returns whether anything changed.
    pub fn probed(&mut self, port: u16, listening: bool) -> bool {
        let Some(i) = self.urls.iter().position(|u| u.port == port) else {
            return false;
        };
        if listening {
            let changed = self.urls[i].state != PortState::Listening;
            self.urls[i].state = PortState::Listening;
            changed
        } else {
            self.urls.remove(i);
            true
        }
    }

    /// Ports that listen now.
    pub fn live(&self) -> usize {
        self.urls
            .iter()
            .filter(|u| u.state == PortState::Listening)
            .count()
    }

    /// Every port, to check again.
    pub fn ports(&self) -> Vec<(u16, bool)> {
        self.urls
            .iter()
            .map(|u| (u.port, ipv6_fallback(&u.url)))
            .collect()
    }
}

/// `localhost` and IPv6 hosts are also tried on `[::1]`.
pub fn ipv6_fallback(url: &str) -> bool {
    url.contains("://localhost:") || url.contains("://[")
}

/// One probe for the `port-probe` thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub tab: TabId,
    pub port: u16,
    /// Also try `[::1]` when `127.0.0.1` refuses.
    pub ipv6: bool,
    /// Attempts left after this one (a URL printed before its server
    /// listens).
    pub retries: u8,
}

/// Handle to the `port-probe` thread: probes run there, never on the UI
/// thread; without work it sleeps on its channel (no periodic polling).
pub struct PortProber {
    tx: Sender<Probe>,
}

impl PortProber {
    /// `on_result(tab, port, listening)` runs on the thread.
    pub fn spawn(
        retry_every: Duration,
        on_result: impl Fn(TabId, u16, bool) + Send + 'static,
    ) -> std::io::Result<Self> {
        Self::spawn_with(retry_every, listens, on_result)
    }

    /// [`Self::spawn`] with the check of a port injected (tests).
    fn spawn_with(
        retry_every: Duration,
        check: impl Fn(u16, bool) -> bool + Send + 'static,
        on_result: impl Fn(TabId, u16, bool) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Probe>();
        std::thread::Builder::new()
            .name("port-probe".into())
            .spawn(move || {
                let mut waiting: Vec<(Instant, Probe)> = Vec::new();
                loop {
                    let next = waiting.iter().map(|(at, _)| *at).min();
                    let received = match next {
                        Some(at) => {
                            match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                                Ok(probe) => Some(probe),
                                Err(RecvTimeoutError::Timeout) => None,
                                Err(RecvTimeoutError::Disconnected) => return,
                            }
                        }
                        None => match rx.recv() {
                            Ok(probe) => Some(probe),
                            Err(_) => return,
                        },
                    };
                    let now = Instant::now();
                    let mut due: Vec<Probe> = received.into_iter().collect();
                    waiting.retain(|(at, probe)| {
                        if *at <= now {
                            due.push(*probe);
                            false
                        } else {
                            true
                        }
                    });
                    for probe in due {
                        if check(probe.port, probe.ipv6) {
                            on_result(probe.tab, probe.port, true);
                        } else if probe.retries > 0 {
                            let retry = Probe {
                                retries: probe.retries - 1,
                                ..probe
                            };
                            waiting.push((Instant::now() + retry_every, retry));
                        } else {
                            on_result(probe.tab, probe.port, false);
                        }
                    }
                }
            })?;
        Ok(Self { tx })
    }

    pub fn probe(&self, probe: Probe) {
        let _ = self.tx.send(probe);
    }
}

/// Something accepts connections on `port` of this machine.
fn listens(port: u16, ipv6: bool) -> bool {
    let v4 = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    if TcpStream::connect_timeout(&v4, PROBE_TIMEOUT).is_ok() {
        return true;
    }
    ipv6 && TcpStream::connect_timeout(
        &SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
        PROBE_TIMEOUT,
    )
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn lines(bytes: &[u8]) -> Vec<String> {
        let mut filter = PlainLineFilter::default();
        let mut out = Vec::new();
        // Every line (the slow path), to check the filtering itself.
        filter.filter(bytes, |l| out.push(String::from_utf8_lossy(l).into_owned()));
        out
    }

    #[test]
    fn fast_path_skips_lines_without_a_host_and_keeps_the_rest() {
        let mut filter = PlainLineFilter::default();
        let mut out = Vec::new();
        // No host: nothing reaches the parser.
        filter.feed(b"\x1b[31mbuild\x1b[0m ok\r\nmore\r\n", |l| {
            out.push(String::from_utf8_lossy(l).into_owned())
        });
        assert!(out.is_empty());
        // A host split between two reads.
        for chunk in [&b"ready at http://loc"[..], b"alhost:3000/ now\n"] {
            filter.feed(chunk, |l| out.push(String::from_utf8_lossy(l).into_owned()));
        }
        assert_eq!(out, ["ready at http://localhost:3000/ now"]);
        // A line started (with its host) in a read without a host after it.
        out.clear();
        filter.feed(b"x\nListening on 127.0.0.1:", |l| {
            out.push(String::from_utf8_lossy(l).into_owned())
        });
        filter.feed(b"8080\nplain\n", |l| {
            out.push(String::from_utf8_lossy(l).into_owned())
        });
        // Reads with a host take the slow path: their other lines come too.
        assert!(
            out.iter().any(|l| l == "Listening on 127.0.0.1:8080"),
            "{out:?}"
        );
        // A colored line without a host after the last newline is kept
        // for the next read, which brings the host.
        out.clear();
        filter.feed(b"done\n\x1b[36m  Local: ", |l| {
            out.push(String::from_utf8_lossy(l).into_owned())
        });
        filter.feed(b"http://localhost:5173/\x1b[39m\n", |l| {
            out.push(String::from_utf8_lossy(l).into_owned())
        });
        assert!(
            out.iter().any(|l| l == "  Local: http://localhost:5173/"),
            "{out:?}"
        );
    }

    fn urls(output: &[u8]) -> Vec<(String, u16)> {
        let mut filter = PlainLineFilter::default();
        let mut out = Vec::new();
        filter.feed(output, |l| out.extend(scan_line(l)));
        out
    }

    fn url(s: &str, port: u16) -> (String, u16) {
        (s.to_owned(), port)
    }

    #[test]
    fn tab_ports_keep_the_most_recent_and_drop_dead_ones() {
        let now = Instant::now();
        let mut ports = TabPorts::default();
        assert!(ports.detected("http://localhost:3000".into(), 3000, now));
        assert!(ports.detected("http://localhost:5173/".into(), 5173, now));
        assert!(!ports.probed(9999, true));
        assert!(ports.probed(3000, true));
        assert_eq!(ports.live(), 1);
        // The same port again: new URL, most recent, no probe while it
        // listens.
        assert!(!ports.detected("http://127.0.0.1:3000/api".into(), 3000, now));
        assert_eq!(
            ports.urls.last().map(|u| u.url.as_str()),
            Some("http://127.0.0.1:3000/api")
        );
        assert!(ports.probed(5173, false));
        assert_eq!(ports.urls.len(), 1);
        for port in 1..=20 {
            ports.detected(format!("http://localhost:{port}"), port, now);
        }
        assert_eq!(ports.urls.len(), MAX_URLS_PER_TAB);
        assert_eq!(ports.urls[0].port, 5);
        assert_eq!(
            ports.ports()[0],
            (5, true),
            "localhost is also tried on [::1]"
        );
        assert!(!ipv6_fallback("http://127.0.0.1:80"));
    }

    /// Only keeps a broken test from hanging.
    const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);

    /// A prober whose check is `check(port, attempt)`, attempts counted from
    /// 1: no real sockets, so no port another test can take.
    fn fake_prober(
        check: impl Fn(u16, usize) -> bool + Send + 'static,
    ) -> (
        PortProber,
        mpsc::Receiver<(TabId, u16, bool)>,
        Arc<AtomicUsize>,
    ) {
        let (tx, rx) = mpsc::channel();
        let attempts = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&attempts);
        let prober = PortProber::spawn_with(
            Duration::from_millis(1),
            move |port, _| check(port, counted.fetch_add(1, Ordering::SeqCst) + 1),
            move |tab, port, listening| {
                let _ = tx.send((tab, port, listening));
            },
        )
        .expect("spawn");
        (prober, rx, attempts)
    }

    fn probe(port: u16, retries: u8) -> Probe {
        Probe {
            tab: TabId(7),
            port,
            ipv6: false,
            retries,
        }
    }

    #[test]
    fn prober_finds_a_listening_port_and_gives_up_on_a_closed_one() {
        let (prober, rx, attempts) = fake_prober(|port, _| port == 3000);
        prober.probe(probe(3000, 0));
        assert_eq!(
            rx.recv_timeout(ANSWER_TIMEOUT).expect("answer"),
            (TabId(7), 3000, true)
        );
        assert_eq!(attempts.swap(0, Ordering::SeqCst), 1);
        prober.probe(probe(4000, PROBE_RETRIES));
        assert_eq!(
            rx.recv_timeout(ANSWER_TIMEOUT).expect("answer"),
            (TabId(7), 4000, false)
        );
        // The first attempt and every retry, then it gave up.
        assert_eq!(
            attempts.load(Ordering::SeqCst),
            1 + usize::from(PROBE_RETRIES)
        );
    }

    #[test]
    fn prober_sees_a_server_that_starts_late() {
        let (prober, rx, attempts) = fake_prober(|_, attempt| attempt > 1);
        prober.probe(probe(3000, PROBE_RETRIES));
        assert_eq!(
            rx.recv_timeout(ANSWER_TIMEOUT).expect("answer"),
            (TabId(7), 3000, true)
        );
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn listens_sees_an_open_port() {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("addr").port();
        // A loaded machine can take longer than one PROBE_TIMEOUT to accept.
        let deadline = Instant::now() + ANSWER_TIMEOUT;
        while !listens(port, false) {
            assert!(Instant::now() < deadline, "port {port} never answered");
        }
    }

    #[test]
    fn filter_strips_escapes_and_splits_lines() {
        let out = lines(
            b"\x1b[1;32mgreen\x1b[0m\r\n\x1b]0;title\x07plain\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\n\x1bPdcs\x1b\\\x1b(Bafter\nlast",
        );
        assert_eq!(out, ["green", "plainlink", "after"]);
    }

    #[test]
    fn filter_keeps_state_across_reads() {
        let mut filter = PlainLineFilter::default();
        let mut out = Vec::new();
        for chunk in [
            &b"http://localhost:\x1b["[..],
            b"1m51",
            b"73\x1b[22",
            b"m/\n",
        ] {
            filter.feed(chunk, |l| out.push(String::from_utf8_lossy(l).into_owned()));
        }
        assert_eq!(out, ["http://localhost:5173/"]);
    }

    #[test]
    fn long_lines_are_dropped_up_to_their_end() {
        let mut long = vec![b'x'; MAX_LINE + 10];
        long.extend_from_slice(b" http://localhost:3000\nhttp://localhost:4000\n");
        assert_eq!(urls(&long), [url("http://localhost:4000", 4000)]);
    }

    #[test]
    fn vite_with_colors() {
        let out = b"\r\n  \x1b[32m\x1b[1mVITE\x1b[22m v5.2.0\x1b[39m  \x1b[2mready in \x1b[0m\x1b[1m312\x1b[22m\x1b[2m\x1b[0m ms\x1b[22m\r\n\r\n  \x1b[32m\xe2\x9e\x9c\x1b[39m  \x1b[1mLocal\x1b[22m:   \x1b[36mhttp://localhost:\x1b[1m5173\x1b[22m/\x1b[39m\r\n  \x1b[32m\xe2\x9e\x9c\x1b[39m  \x1b[1mNetwork\x1b[22m\x1b[2m: use \x1b[22m\x1b[1m--host\x1b[22m\x1b[2m to expose\x1b[22m\r\n";
        assert_eq!(urls(out), [url("http://localhost:5173/", 5173)]);
    }

    #[test]
    fn nextjs() {
        let out = b"  \xe2\x96\xb2 Next.js 14.2.3\n  - Local:        http://localhost:3000\n  - Environments: .env.local\n\n \xe2\x9c\x93 Ready in 1.8s\n";
        assert_eq!(urls(out), [url("http://localhost:3000", 3000)]);
    }

    #[test]
    fn axum_and_actix() {
        let axum = b"\x1b[2m2026-12-05T14:00:00.000Z\x1b[0m \x1b[32m INFO\x1b[0m \x1b[2mserver\x1b[0m\x1b[2m:\x1b[0m listening on 127.0.0.1:3000\n";
        assert_eq!(urls(axum), [url("http://127.0.0.1:3000", 3000)]);
        let actix = b"[2026-12-05T14:00:00Z INFO  actix_server::builder] starting 8 workers\n[2026-12-05T14:00:00Z INFO  actix_server::server] starting service: \"actix-web-service-0.0.0.0:8080\", workers: 8, listening on: 0.0.0.0:8080\n";
        assert_eq!(urls(actix), [url("http://localhost:8080", 8080)]);
    }

    #[test]
    fn python_http_server() {
        let out = b"Serving HTTP on 0.0.0.0 port 8000 (http://0.0.0.0:8000/) ...\n";
        assert_eq!(urls(out), [url("http://localhost:8000/", 8000)]);
    }

    #[test]
    fn ipv6_https_without_scheme_and_punctuation() {
        assert_eq!(
            urls(b"Listening on http://[::1]:4000\n"),
            [url("http://[::1]:4000", 4000)]
        );
        assert_eq!(
            urls(b"bound to [::]:9000, ready\n"),
            [url("http://localhost:9000", 9000)]
        );
        assert_eq!(
            urls(b"Open https://localhost:8443/app/index.html.\n"),
            [url("https://localhost:8443/app/index.html", 8443)]
        );
        assert_eq!(
            urls(b"Server running at localhost:5000.\n"),
            [url("http://localhost:5000", 5000)]
        );
        // Two servers on one line.
        assert_eq!(
            urls(b"api http://localhost:3001 web http://127.0.0.1:3000/\n"),
            [
                url("http://localhost:3001", 3001),
                url("http://127.0.0.1:3000/", 3000)
            ]
        );
    }

    #[test]
    fn lines_without_a_local_host() {
        for line in [
            &b"Compiled successfully in 1.2s"[..],
            b"Listening on port 3000",
            b"http://example.com:8080/",
            b"see https://docs.rs/localhostish:9",
            b"version 127.0.0.10:5 and 1127.0.0.1:80",
            b"localhost without a port",
            b"localhost:99999 is not a port",
            b"localhost:0",
            b"mylocalhost:3000",
            b"localhost:3000abc",
        ] {
            let mut line = line.to_vec();
            line.push(b'\n');
            assert!(urls(&line).is_empty(), "{}", String::from_utf8_lossy(&line));
        }
    }
}
