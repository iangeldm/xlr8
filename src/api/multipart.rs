//! `multipart/form-data` (SPEC 28): the body is a chain of byte pieces and
//! files, so files are read as they are sent, never held in memory.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};

use super::model::random_u64;

/// One field, its variables resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    Text { name: String, value: String },
    File { name: String, path: PathBuf },
}

#[derive(Debug)]
enum Piece {
    Bytes(Cursor<Vec<u8>>),
    File(PathBuf, Option<File>),
}

/// The encoded body, read once.
#[derive(Debug)]
pub struct Multipart {
    pub boundary: String,
    pub length: u64,
    pieces: VecDeque<Piece>,
}

impl Multipart {
    pub fn new(parts: &[Part]) -> io::Result<Self> {
        let boundary = format!("----xlr8{:016x}{:016x}", random_u64(), random_u64());
        let mut pieces = VecDeque::new();
        let mut length = 0;
        let mut text = Vec::new();
        for part in parts {
            text.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            match part {
                Part::Text { name, value } => {
                    text.extend_from_slice(
                        format!(
                            "Content-Disposition: form-data; name=\"{}\"\r\n\r\n{value}\r\n",
                            quote(name)
                        )
                        .as_bytes(),
                    );
                }
                Part::File { name, path } => {
                    let size = std::fs::metadata(path)
                        .map_err(|err| {
                            io::Error::new(err.kind(), format!("{}: {err}", path.display()))
                        })?
                        .len();
                    let file_name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    text.extend_from_slice(
                        format!(
                            "Content-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\n\
                             Content-Type: {}\r\n\r\n",
                            quote(name),
                            quote(&file_name),
                            mime(path)
                        )
                        .as_bytes(),
                    );
                    length += text.len() as u64 + size;
                    pieces.push_back(Piece::Bytes(Cursor::new(std::mem::take(&mut text))));
                    pieces.push_back(Piece::File(path.clone(), None));
                    text.extend_from_slice(b"\r\n");
                }
            }
        }
        text.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        length += text.len() as u64;
        pieces.push_back(Piece::Bytes(Cursor::new(text)));
        Ok(Self {
            boundary,
            length,
            pieces,
        })
    }

    pub fn content_type(&self) -> String {
        format!("multipart/form-data; boundary={}", self.boundary)
    }
}

impl Read for Multipart {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while let Some(piece) = self.pieces.front_mut() {
            let n = match piece {
                Piece::Bytes(bytes) => bytes.read(buf)?,
                Piece::File(path, file) => {
                    if file.is_none() {
                        *file = Some(File::open(&*path)?);
                    }
                    match file {
                        Some(file) => file.read(buf)?,
                        None => 0,
                    }
                }
            };
            if n > 0 || buf.is_empty() {
                return Ok(n);
            }
            self.pieces.pop_front();
        }
        Ok(0)
    }
}

/// A quoted-string value, as browsers escape it.
fn quote(value: &str) -> String {
    value
        .replace('"', "%22")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// The content type of a file, by extension.
pub fn mime(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "json" => "application/json",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "txt" | "md" | "log" => "text/plain",
        "csv" => "text/csv",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "mp4" => "video/mp4",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::store::TempDir;

    #[test]
    fn fields_files_and_quotes() {
        let dir = TempDir::new("multipart");
        let path = dir.0.join("a.json");
        std::fs::write(&path, b"{\"x\":1}").expect("write");
        let mut body = Multipart::new(&[
            Part::Text {
                name: "na\"me".to_owned(),
                value: "v".to_owned(),
            },
            Part::File {
                name: "f".to_owned(),
                path,
            },
        ])
        .expect("encode");
        let boundary = body.boundary.clone();
        let mut out = Vec::new();
        body.read_to_end(&mut out).expect("read");
        assert_eq!(out.len() as u64, body.length);
        let expected = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"na%22me\"\r\n\r\nv\r\n\
             --{boundary}\r\nContent-Disposition: form-data; name=\"f\"; filename=\"a.json\"\r\n\
             Content-Type: application/json\r\n\r\n{{\"x\":1}}\r\n--{boundary}--\r\n"
        );
        assert_eq!(String::from_utf8(out).expect("utf8"), expected);
    }

    #[test]
    fn a_missing_file_is_an_error() {
        let part = Part::File {
            name: "f".to_owned(),
            path: PathBuf::from("no/such/file"),
        };
        assert!(Multipart::new(&[part]).is_err());
    }
}
