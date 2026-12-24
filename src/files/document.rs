//! A file opened in the viewer (SPEC 13): read in `fs-worker`, decoded and
//! split into lines once, then shared read-only with the UI.
//!
//! - UTF-8; a UTF-16 LE/BE byte order mark decodes as UTF-16; any other
//!   invalid byte shows as `U+FFFD`.
//! - `\r\n` and lone `\r` become `\n`, so lines paint the same everywhere.
//! - Guards: a NUL byte in the first [`BINARY_SNIFF`] bytes is a binary
//!   file (only those bytes are read); over [`LARGE_BYTES`] or
//!   [`LARGE_LINES`] lines is a large file (opened only as plain text, on
//!   request); over [`HARD_CAP`] is never read.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use super::code_buffer::{Encoding, LineEnding, from_windows_1252};
use crate::media::MediaKind;

/// Identifier of a loaded document (the request that read it).
pub type DocId = u64;
/// Modification time and size of a file.
pub type Stamp = (Option<SystemTime>, u64);

/// Bytes looked at for a NUL to call a file binary.
pub const BINARY_SNIFF: usize = 8 * 1024;
/// Larger files open only as plain text, on request.
pub const LARGE_BYTES: u64 = 5 * 1024 * 1024;
/// Files with more lines open only as plain text, on request.
pub const LARGE_LINES: usize = 100_000;
/// Never read: only «Open in editor».
pub const HARD_CAP: u64 = 64 * 1024 * 1024;
/// Characters of a line painted; the rest shows as `…` (copy keeps it).
pub const MAX_PAINTED_CHARS: usize = 10_000;
/// Columns per tab stop.
pub const TAB_WIDTH: usize = 4;

/// A decoded text file.
#[derive(Debug, Clone)]
pub struct Document {
    pub id: DocId,
    pub path: PathBuf,
    pub text: Arc<str>,
    /// Byte offset where each line starts; 10 000 lines ≈ 40 KB.
    pub line_starts: Arc<[u32]>,
    /// Without highlighting (a large file forced open, or a failure).
    pub plain: bool,
    /// Widest line in display columns (tabs expanded), at most
    /// [`MAX_PAINTED_CHARS`] + 1: the horizontal scroll range.
    pub max_columns: u32,
    /// Original line ending style on disk (SPEC 18).
    pub line_ending: LineEnding,
    /// How the file is written on disk.
    pub encoding: Encoding,
    /// Last-modified timestamp read from disk when opened.
    pub mtime: Option<SystemTime>,
}

impl Document {
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    /// Byte range of line `i` in `text`, without its `\n`.
    pub fn line_range(&self, i: usize) -> std::ops::Range<usize> {
        let Some(&start) = self.line_starts.get(i) else {
            return self.text.len()..self.text.len();
        };
        let start = start as usize;
        let end = self
            .line_starts
            .get(i + 1)
            .map_or(self.text.len(), |&next| (next as usize).saturating_sub(1));
        start..end.max(start)
    }

    /// Line `i` without its `\n` (empty past the end).
    pub fn line(&self, i: usize) -> &str {
        self.text.get(self.line_range(i)).unwrap_or("")
    }
}

/// Why a file does not open as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    Binary {
        size: u64,
    },
    /// Shown by the media viewer instead (SPEC 23): when it was written and
    /// its size tell a reload whether it changed.
    Media(MediaKind, Stamp),
    TooLarge {
        size: u64,
        lines: Option<u32>,
    },
    Io(String),
}

/// Reads `path` as document `id`. `force_plain` opens a large file (up to
/// [`HARD_CAP`]) without highlighting.
pub fn load(id: DocId, path: &Path, force_plain: bool) -> Result<Document, OpenError> {
    let io = |err: std::io::Error| OpenError::Io(err.to_string());
    let meta = std::fs::metadata(path).map_err(io)?;
    let size = meta.len();
    let mtime = meta.modified().ok();
    let mut file = std::fs::File::open(path).map_err(io)?;
    // The head first: a binary file is not read any further.
    let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0).min(BINARY_SNIFF));
    file.by_ref()
        .take(BINARY_SNIFF as u64)
        .read_to_end(&mut bytes)
        .map_err(io)?;
    // Before the size limits: the viewer has its own. SVG and PDF stay as
    // they were until the viewer draws them.
    let kind = MediaKind::detect(path, &bytes);
    if let Some(kind @ (MediaKind::Raster(_) | MediaKind::Pdf)) = kind {
        return Err(OpenError::Media(kind, (mtime, size)));
    }
    // A drawing shows whatever its size: a large one only loses the
    // highlighting of its code.
    let drawing = kind == Some(MediaKind::Svg);
    if size > HARD_CAP || (size > LARGE_BYTES && !force_plain && !drawing) {
        return Err(OpenError::TooLarge { size, lines: None });
    }
    // Compressed SVG: shown and read, never written back.
    let compressed = drawing && bytes.starts_with(&[0x1F, 0x8B]);
    if is_binary(&bytes) && !compressed {
        return Err(OpenError::Binary { size });
    }
    file.read_to_end(&mut bytes).map_err(io)?;
    if compressed {
        // Bounded: a small file may unpack to any size.
        let mut unpacked = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_slice())
            .take(HARD_CAP + 1)
            .read_to_end(&mut unpacked)
            .map_err(io)?;
        if unpacked.len() as u64 > HARD_CAP {
            return Err(OpenError::TooLarge { size, lines: None });
        }
        bytes = unpacked;
    }
    let force_plain = force_plain || compressed || (drawing && size > LARGE_BYTES);
    let encoding = Encoding::of(&bytes);
    let decoded = decode(&bytes);
    let line_ending = if decoded.contains("\r\n") {
        LineEnding::Crlf
    } else {
        LineEnding::Lf
    };
    let text = normalize_newlines(decoded);
    let starts = line_starts(&text);
    if starts.len() > LARGE_LINES && !force_plain && !drawing {
        return Err(OpenError::TooLarge {
            size,
            lines: Some(u32::try_from(starts.len()).unwrap_or(u32::MAX)),
        });
    }
    let max_columns = widest_line(&text);
    Ok(Document {
        id,
        path: path.to_path_buf(),
        text: Arc::from(text),
        line_starts: Arc::from(starts),
        plain: force_plain,
        max_columns,
        line_ending,
        encoding,
        mtime,
    })
}

/// A document made from `text` instead of a file (the Git Output window,
/// SPEC 17): plain, never highlighted. `path` only names it.
pub fn from_text(id: DocId, path: &Path, text: String) -> Document {
    let text = normalize_newlines(text);
    let starts = line_starts(&text);
    let max_columns = widest_line(&text);
    Document {
        id,
        path: path.to_path_buf(),
        text: Arc::from(text),
        line_starts: Arc::from(starts),
        plain: true,
        max_columns,
        line_ending: LineEnding::Lf,
        encoding: Encoding::Utf8,
        mtime: None,
    }
}

/// A NUL byte in `head` (a UTF-16 file, with its byte order mark, is text).
pub fn is_binary(head: &[u8]) -> bool {
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        return false;
    }
    head.iter().take(BINARY_SNIFF).any(|&b| b == 0)
}

/// A whole file in the encoding [`Encoding::of`] tells, without its BOM;
/// invalid sequences become `U+FFFD`.
pub fn decode(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], le: bool| {
        let units = bytes.chunks(2).map(|c| {
            let pair = [c[0], c.get(1).copied().unwrap_or(0)];
            if le {
                u16::from_le_bytes(pair)
            } else {
                u16::from_be_bytes(pair)
            }
        });
        char::decode_utf16(units)
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>()
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, true);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, false);
    }
    if Encoding::of(bytes) == Encoding::Windows1252 {
        return from_windows_1252(bytes);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

/// `\r\n` and lone `\r` to `\n`.
pub fn normalize_newlines(text: String) -> String {
    if !text.contains('\r') {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

/// Byte offset of every line start (one line for an empty text).
pub fn line_starts(text: &str) -> Vec<u32> {
    let mut starts = vec![0u32];
    starts.extend(
        text.bytes()
            .enumerate()
            .filter(|&(_, b)| b == b'\n')
            .map(|(i, _)| u32::try_from(i + 1).unwrap_or(u32::MAX)),
    );
    starts
}

/// Matches the viewer's search returns at most.
pub const MAX_MATCHES: usize = 10_000;

/// Every match of `needle` in `text` as `(line, start byte, end byte)` of
/// that line, in order, without overlaps, at most `cap`. Literal text;
/// without `case_sensitive` characters compare by their lowercase form.
/// Matches do not cross lines.
pub fn find_all(
    text: &str,
    line_starts: &[u32],
    needle: &str,
    case_sensitive: bool,
    cap: usize,
) -> Vec<(u32, u32, u32)> {
    let mut out = Vec::new();
    if needle.is_empty() || needle.contains('\n') {
        return out;
    }
    let ascii_needle = needle.is_ascii();
    let needle_bytes = needle.as_bytes();
    let first_lo = needle_bytes[0].to_ascii_lowercase();
    let first_hi = needle_bytes[0].to_ascii_uppercase();
    let needle_chars: Vec<char> = if case_sensitive {
        Vec::new()
    } else {
        needle.chars().collect()
    };
    let same =
        |a: char, b: char| a == b || (!case_sensitive && a.to_lowercase().eq(b.to_lowercase()));
    let mut chars_scratch: Vec<(usize, char)> = Vec::new();
    for (i, &start) in line_starts.iter().enumerate() {
        let start = start as usize;
        let end = line_starts
            .get(i + 1)
            .map_or(text.len(), |&n| (n as usize).saturating_sub(1));
        let line = text.get(start..end.max(start)).unwrap_or("");
        if case_sensitive {
            let mut from = 0;
            while let Some(at) = line[from..].find(needle) {
                let a = from + at;
                out.push((i as u32, a as u32, (a + needle.len()) as u32));
                if out.len() >= cap {
                    return out;
                }
                from = a + needle.len();
            }
            continue;
        }
        // ASCII fast path: zero per-line allocation when both needle and line
        // are pure ASCII (no Unicode case-folding edge cases like İ / K).
        if ascii_needle && line.is_ascii() {
            let hay = line.as_bytes();
            let nlen = needle_bytes.len();
            let mut pos = 0;
            while pos + nlen <= hay.len() {
                let b = hay[pos];
                if (b == first_lo || b == first_hi)
                    && hay[pos..pos + nlen].eq_ignore_ascii_case(needle_bytes)
                {
                    out.push((i as u32, pos as u32, (pos + nlen) as u32));
                    if out.len() >= cap {
                        return out;
                    }
                    pos += nlen;
                } else {
                    pos += 1;
                }
            }
            continue;
        }
        chars_scratch.clear();
        chars_scratch.extend(line.char_indices());
        let mut k = 0;
        while k + needle_chars.len() <= chars_scratch.len() {
            let hit = needle_chars
                .iter()
                .enumerate()
                .all(|(j, &n)| same(chars_scratch[k + j].1, n));
            if hit {
                let a = chars_scratch[k].0;
                let b = chars_scratch
                    .get(k + needle_chars.len())
                    .map_or(line.len(), |&(byte, _)| byte);
                out.push((i as u32, a as u32, b as u32));
                if out.len() >= cap {
                    return out;
                }
                k += needle_chars.len();
            } else {
                k += 1;
            }
        }
    }
    out
}

/// Display columns of the widest line of `text`.
fn widest_line(text: &str) -> u32 {
    let widest = text.split('\n').map(display_columns).max().unwrap_or(0);
    u32::try_from(widest).unwrap_or(u32::MAX)
}

/// Display columns of `line` with tabs expanded, capped at
/// [`MAX_PAINTED_CHARS`] + 1.
pub fn display_columns(line: &str) -> usize {
    let mut col = 0usize;
    for c in line.chars() {
        col = if c == '\t' {
            (col / TAB_WIDTH + 1) * TAB_WIDTH
        } else {
            col + 1
        };
        if col > MAX_PAINTED_CHARS {
            return MAX_PAINTED_CHARS + 1;
        }
    }
    col
}

/// Display column where byte `byte` of `line` starts (tabs expanded).
pub fn column_of_byte(line: &str, byte: usize) -> usize {
    let mut col = 0usize;
    for (i, c) in line.char_indices() {
        if i >= byte {
            break;
        }
        col = if c == '\t' {
            (col / TAB_WIDTH + 1) * TAB_WIDTH
        } else {
            col + 1
        };
    }
    col
}

/// Byte offset of the character boundary nearest display column `col`
/// (a click in the middle of a tab goes to its nearest edge).
pub fn byte_of_column(line: &str, col: usize) -> usize {
    let mut at = 0usize;
    for (i, c) in line.char_indices() {
        let next = if c == '\t' {
            (at / TAB_WIDTH + 1) * TAB_WIDTH
        } else {
            at + 1
        };
        if col < next {
            return if col - at <= (next - at) / 2 {
                i
            } else {
                i + c.len_utf8()
            };
        }
        at = next;
    }
    line.len()
}

/// The painted text of `line` without colors (tests check the colored
/// runs of the viewer against it): tabs expanded, display columns
/// `[first, first + count)`, and `…` when the line goes past
/// [`MAX_PAINTED_CHARS`] inside that window.
#[cfg(test)]
pub fn painted_slice(line: &str, first: usize, count: usize) -> String {
    let end = first.saturating_add(count);
    let mut out = String::new();
    let mut col = 0usize;
    for c in line.chars() {
        if col >= end {
            break;
        }
        if col >= MAX_PAINTED_CHARS {
            if col >= first {
                out.push('…');
            }
            break;
        }
        if c == '\t' {
            let next = (col / TAB_WIDTH + 1) * TAB_WIDTH;
            for k in col..next {
                if k >= first && k < end {
                    out.push(' ');
                }
            }
            col = next;
        } else {
            if col >= first {
                out.push(c);
            }
            col += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_file(tag: &str, bytes: &[u8]) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path =
            std::env::temp_dir().join(format!("xlr8-doc-{tag}-{}-{nanos}", std::process::id()));
        fs::write(&path, bytes).expect("temp file");
        path
    }

    #[test]
    fn a_file_is_saved_in_the_encoding_it_had() {
        let text = "\u{FEFF}ñandú 🚀\r\nend\r\n";
        let le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        for bytes in [text.as_bytes(), &text.as_bytes()[3..], &le, &be] {
            let path = temp_file("encoding", bytes);
            let doc = load(1, &path, false).expect("text");
            assert_eq!(&*doc.text, "ñandú 🚀\nend\n");
            let buffer = crate::files::code_buffer::CodeBuffer::from_normalized(
                &doc.text,
                doc.line_ending,
                doc.encoding,
                doc.mtime,
            );
            assert_eq!(buffer.serialize_bytes(false), bytes, "{:?}", doc.encoding);
            let _ = fs::remove_file(&path);
        }
    }

    #[test]
    fn lines_and_newlines() {
        let path = temp_file("lines", b"a\r\nb\rc\n\td\n");
        let doc = load(1, &path, false).expect("text");
        assert_eq!(&*doc.text, "a\nb\nc\n\td\n");
        assert_eq!(doc.line_count(), 5);
        assert_eq!(doc.line(0), "a");
        assert_eq!(doc.line(3), "\td");
        assert_eq!(doc.line(4), "");
        assert_eq!(doc.line(9), "");
        assert_eq!(doc.max_columns, 5);
        assert!(!doc.plain);
        assert_eq!(doc.line_ending, LineEnding::Crlf);
        assert_eq!(doc.encoding, Encoding::Utf8);
        assert!(doc.mtime.is_some());
        let _ = fs::remove_file(path);

        let bom_path = temp_file("bom", b"\xEF\xBB\xBFhello\nworld");
        let bom_doc = load(2, &bom_path, false).expect("bom");
        assert_eq!(bom_doc.encoding, Encoding::Utf8Bom);
        assert_eq!(bom_doc.line_ending, LineEnding::Lf);
        assert_eq!(&*bom_doc.text, "hello\nworld");
        let _ = fs::remove_file(bom_path);
    }

    #[test]
    fn encodings() {
        assert_eq!(decode(b"\xEF\xBB\xBFhola"), "hola");
        assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
        assert_eq!(decode(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
        assert_eq!(decode(b"a\xFFb"), "aÿb");
        assert_eq!(decode(b"\x80 caf\xE9 \x93x\x94"), "€ café “x”");
        // UTF-8 with one damaged byte is not taken for something else.
        assert_eq!(decode("ñandú ".as_bytes()), "ñandú ");
        assert_eq!(decode(b"\xC3\xB1and\xC3\xBA \xFF"), "ñandú \u{FFFD}");
    }

    #[test]
    fn latin_1_comes_back_byte_by_byte_and_grows_to_utf_8() {
        use crate::files::code_buffer::CodeBuffer;
        let mut bytes: Vec<u8> = (0x20..=0xFF).collect();
        bytes.extend(b"\r\nma\xF1ana\r\n");
        let path = temp_file("latin", &bytes);
        let doc = load(1, &path, false).expect("text");
        let _ = fs::remove_file(&path);
        assert_eq!(doc.encoding, Encoding::Windows1252);
        assert_eq!(doc.line(1), "mañana");
        let mut buffer =
            CodeBuffer::from_normalized(&doc.text, doc.line_ending, doc.encoding, doc.mtime);
        assert!(!buffer.widen_encoding());
        assert_eq!(buffer.serialize_bytes(false), bytes);
        buffer.lines[1].push('é');
        assert!(
            buffer
                .serialize_bytes(false)
                .ends_with(b"ma\xF1ana\xE9\r\n")
        );
        // A search looks at the text as the editor has it.
        assert!(buffer.utf8_bytes(false).ends_with("mañanaé\r\n".as_bytes()));
        buffer.lines[1].push('🚀');
        assert!(buffer.widen_encoding());
        assert_eq!(buffer.encoding, Encoding::Utf8);
        assert!(
            buffer
                .serialize_bytes(false)
                .ends_with("mañanaé🚀\r\n".as_bytes())
        );
        // UTF-16 has NULs but is not binary.
        let path = temp_file("utf16", &[0xFF, 0xFE, b'x', 0, b'\n', 0]);
        assert_eq!(&*load(1, &path, false).expect("text").text, "x\n");
        let _ = fs::remove_file(path);
    }

    #[test]
    fn binary_large_and_missing() {
        let mut bytes = vec![b'a'; 100];
        bytes[50] = 0;
        let bin = temp_file("bin", &bytes);
        assert_eq!(
            load(1, &bin, false).unwrap_err(),
            OpenError::Binary { size: 100 }
        );
        // A NUL past the first 8 KB is not looked at.
        let mut late = vec![b'a'; BINARY_SNIFF + 10];
        late[BINARY_SNIFF + 5] = 0;
        let late_path = temp_file("late", &late);
        assert!(load(1, &late_path, false).is_ok());

        let many = "x\n".repeat(LARGE_LINES + 1);
        let lines = temp_file("lines", many.as_bytes());
        assert!(matches!(
            load(1, &lines, false),
            Err(OpenError::TooLarge { lines: Some(_), .. })
        ));
        let forced = load(1, &lines, true).expect("plain");
        assert!(forced.plain);

        let big = temp_file("big", &vec![b'a'; LARGE_BYTES as usize + 1]);
        assert!(matches!(
            load(1, &big, false),
            Err(OpenError::TooLarge { lines: None, .. })
        ));
        assert!(load(1, &big, true).is_ok());

        assert!(matches!(
            load(1, Path::new("/no/such/xlr8/file"), false),
            Err(OpenError::Io(_))
        ));
        for p in [bin, late_path, lines, big] {
            let _ = fs::remove_file(p);
        }
    }

    #[test]
    fn search_finds_every_match() {
        let text = "Año año AÑO\nnada\nfoo foofoo";
        let starts = line_starts(text);
        assert_eq!(
            find_all(text, &starts, "año", false, MAX_MATCHES),
            vec![(0, 0, 4), (0, 5, 9), (0, 10, 14)]
        );
        assert_eq!(
            find_all(text, &starts, "año", true, MAX_MATCHES),
            vec![(0, 5, 9)]
        );
        assert_eq!(
            find_all(text, &starts, "foo", true, MAX_MATCHES),
            vec![(2, 0, 3), (2, 4, 7), (2, 7, 10)]
        );
        // ASCII case-insensitive fast path matches mixed case, non-overlapping
        // repeats, and respects `cap`.
        let ascii = "Foo fOO FOOfoo\naaaa\ncafé FOO";
        let a_starts = line_starts(ascii);
        assert_eq!(
            find_all(ascii, &a_starts, "foo", false, MAX_MATCHES),
            vec![(0, 0, 3), (0, 4, 7), (0, 8, 11), (0, 11, 14), (2, 6, 9)]
        );
        assert_eq!(
            find_all(ascii, &a_starts, "aa", false, MAX_MATCHES),
            vec![(1, 0, 2), (1, 2, 4)]
        );
        assert_eq!(
            find_all(ascii, &a_starts, "foo", false, 2),
            vec![(0, 0, 3), (0, 4, 7)]
        );
        assert!(find_all(text, &starts, "zzz", false, MAX_MATCHES).is_empty());
        assert!(find_all(text, &starts, "", false, MAX_MATCHES).is_empty());
        let many = "ab".repeat(20_000);
        let starts = line_starts(&many);
        assert_eq!(
            find_all(&many, &starts, "a", false, MAX_MATCHES).len(),
            MAX_MATCHES
        );
        assert_eq!(
            find_all(&many, &starts, "B", false, MAX_MATCHES).len(),
            MAX_MATCHES
        );
    }

    #[test]
    fn columns_and_slices() {
        assert_eq!(display_columns("a\tb"), 5);
        assert_eq!(column_of_byte("a\tb", 2), 4);
        assert_eq!(column_of_byte("ñx", 2), 1);
        assert_eq!(byte_of_column("a\tb", 4), 2);
        assert_eq!(byte_of_column("a\tb", 1), 1);
        assert_eq!(byte_of_column("a\tb", 3), 2);
        assert_eq!(byte_of_column("ñx", 1), 2);
        assert_eq!(byte_of_column("ab", 9), 2);
        assert_eq!(painted_slice("a\tb", 0, 10), "a   b");
        assert_eq!(painted_slice("a\tb", 2, 10), "  b");
        assert_eq!(painted_slice("abcdef", 2, 2), "cd");
        let long = "x".repeat(MAX_PAINTED_CHARS + 50);
        assert!(painted_slice(&long, MAX_PAINTED_CHARS - 2, 10).ends_with("xx…"));
        assert_eq!(display_columns(&long), MAX_PAINTED_CHARS + 1);
    }

    #[test]
    fn a_drawing_loads_as_text_and_an_image_goes_to_its_viewer() {
        let sample = |name: &str| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/media")
                .join(name)
        };
        let svg = load(1, &sample("sample.svg"), false).unwrap();
        assert!(svg.text.contains("<svg") && !svg.plain);
        // Compressed: the same text, read only.
        let svgz = load(2, &sample("sample.svgz"), false).unwrap();
        assert_eq!(svgz.text, svg.text);
        assert!(svgz.plain);
        assert!(matches!(
            load(3, &sample("sample.png"), false),
            Err(OpenError::Media(MediaKind::Raster(_), _))
        ));
    }
}
