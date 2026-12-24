//! Export to CSV (RFC 4180) or JSON (SPEC 37): each row is written as it
//! arrives, so nothing of the result stays in memory.

use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicBool, Ordering};

use super::result::{Cell, Column, Flow, RowSink};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Csv,
    Json,
}

impl Format {
    /// By the extension of the chosen file; CSV without a known one.
    pub fn of(path: &std::path::Path) -> Self {
        match path.extension() {
            Some(e) if e.eq_ignore_ascii_case("json") => Self::Json,
            _ => Self::Csv,
        }
    }
}

/// What a cancelled export answers.
pub const CANCELLED: &str = "Export cancelled";

/// Rows between two progress reports.
const PROGRESS_EVERY: u64 = 20_000;

pub struct Export<'a, W: Write> {
    out: BufWriter<W>,
    format: Format,
    /// The JSON keys, already escaped, with their `:`.
    keys: Vec<String>,
    pub rows: u64,
    cancel: &'a AtomicBool,
    progress: &'a mut dyn FnMut(u64),
}

fn io(err: std::io::Error) -> String {
    format!("Cannot write the file: {err}")
}

impl<'a, W: Write> Export<'a, W> {
    pub fn new(
        out: W,
        format: Format,
        cancel: &'a AtomicBool,
        progress: &'a mut dyn FnMut(u64),
    ) -> Self {
        Self {
            out: BufWriter::with_capacity(64 * 1024, out),
            format,
            keys: Vec::new(),
            rows: 0,
            cancel,
            progress,
        }
    }

    /// Closes the document and flushes it.
    pub fn finish(mut self) -> Result<u64, String> {
        if self.format == Format::Json {
            let end: &[u8] = if self.rows == 0 { b"[]\n" } else { b"\n]\n" };
            self.out.write_all(end).map_err(io)?;
        }
        self.out.flush().map_err(io)?;
        Ok(self.rows)
    }

    fn csv_field(&mut self, text: &str) -> std::io::Result<()> {
        if text.is_empty() || text.contains([',', '"', '\n', '\r']) {
            self.out.write_all(b"\"")?;
            let mut rest = text;
            while let Some(at) = rest.find('"') {
                self.out.write_all(&rest.as_bytes()[..=at])?;
                self.out.write_all(b"\"")?;
                rest = &rest[at + 1..];
            }
            self.out.write_all(rest.as_bytes())?;
            self.out.write_all(b"\"")
        } else {
            self.out.write_all(text.as_bytes())
        }
    }

    fn hex(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        for b in bytes {
            write!(self.out, "{b:02x}")?;
        }
        Ok(())
    }

    fn write_row(&mut self, cells: &[Cell<'_>]) -> std::io::Result<()> {
        match self.format {
            Format::Csv => {
                for (i, cell) in cells.iter().enumerate() {
                    if i > 0 {
                        self.out.write_all(b",")?;
                    }
                    match *cell {
                        Cell::Null => {}
                        Cell::Text(t) | Cell::Number(t) => self.csv_field(t)?,
                        Cell::Blob(bytes) => self.hex(bytes)?,
                    }
                }
                self.out.write_all(b"\r\n")
            }
            Format::Json => {
                self.out
                    .write_all(if self.rows == 0 { b"[\n{" } else { b",\n{" })?;
                for (i, cell) in cells.iter().enumerate() {
                    if i > 0 {
                        self.out.write_all(b",")?;
                    }
                    let key = self.keys.get(i).map_or("\"\":", String::as_str);
                    self.out.write_all(key.as_bytes())?;
                    match *cell {
                        Cell::Null => self.out.write_all(b"null")?,
                        Cell::Text(t) => serde_json::to_writer(&mut self.out, t)?,
                        // `NaN` and `Infinity` are not JSON numbers.
                        Cell::Number(t) if is_json_number(t) => {
                            self.out.write_all(t.as_bytes())?;
                        }
                        Cell::Number(t) => serde_json::to_writer(&mut self.out, t)?,
                        Cell::Blob(bytes) => {
                            self.out.write_all(b"\"")?;
                            self.hex(bytes)?;
                            self.out.write_all(b"\"")?;
                        }
                    }
                }
                self.out.write_all(b"}")
            }
        }
    }
}

fn is_json_number(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    digits.starts_with(|c: char| c.is_ascii_digit())
        && digits
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'E' | b'+' | b'-'))
}

/// JSON keys cannot repeat: `a`, `a_2`, `a_3`.
fn unique_keys(columns: &[Column]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    columns
        .iter()
        .map(|c| {
            let mut name = c.name.clone();
            let mut n = 1;
            while !seen.insert(name.clone()) {
                n += 1;
                name = format!("{}_{n}", c.name);
            }
            format!("{}:", serde_json::Value::String(name))
        })
        .collect()
}

impl<W: Write> RowSink for Export<'_, W> {
    fn columns(&mut self, columns: Vec<Column>) -> Result<(), String> {
        match self.format {
            Format::Csv => {
                for (i, column) in columns.iter().enumerate() {
                    if i > 0 {
                        self.out.write_all(b",").map_err(io)?;
                    }
                    self.csv_field(&column.name).map_err(io)?;
                }
                self.out.write_all(b"\r\n").map_err(io)?;
            }
            Format::Json => self.keys = unique_keys(&columns),
        }
        Ok(())
    }

    fn row(&mut self, cells: &[Cell<'_>]) -> Result<Flow, String> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(CANCELLED.to_owned());
        }
        self.write_row(cells).map_err(io)?;
        self.rows += 1;
        if self.rows.is_multiple_of(PROGRESS_EVERY) {
            (self.progress)(self.rows);
        }
        Ok(Flow::More)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn export(format: Format, names: &[&str], rows: &[&[Cell<'_>]]) -> String {
        let cancel = AtomicBool::new(false);
        let mut progress = |_| {};
        let mut out = Vec::new();
        let mut sink = Export::new(&mut out, format, &cancel, &mut progress);
        sink.columns(
            names
                .iter()
                .map(|n| Column {
                    name: (*n).to_owned(),
                    type_name: String::new(),
                })
                .collect(),
        )
        .expect("columns");
        for row in rows {
            sink.row(row).expect("row");
        }
        sink.finish().expect("finish");
        String::from_utf8(out).expect("utf-8")
    }

    #[test]
    fn csv_escapes() {
        let row: &[Cell] = &[
            Cell::Text("a,b"),
            Cell::Text("say \"hi\""),
            Cell::Text("two\nlines"),
            Cell::Null,
            Cell::Text(""),
            Cell::Blob(&[0xab, 1]),
        ];
        assert_eq!(
            export(Format::Csv, &["a", "b", "c", "d", "e", "f"], &[row]),
            "a,b,c,d,e,f\r\n\"a,b\",\"say \"\"hi\"\"\",\"two\nlines\",,\"\",ab01\r\n"
        );
    }

    #[test]
    fn json_types() {
        let row: &[Cell] = &[
            Cell::Number("-1.5e3"),
            Cell::Number("NaN"),
            Cell::Null,
            Cell::Text("1"),
        ];
        let text = export(Format::Json, &["n", "nan", "z", "n"], &[row, row]);
        let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        assert_eq!(value[1]["n"].as_f64(), Some(-1500.0));
        assert_eq!(value[0]["nan"], "NaN");
        assert!(value[0]["z"].is_null());
        assert_eq!(value[0]["n_2"], "1");
        assert_eq!(export(Format::Json, &["n"], &[]), "[]\n");
    }
}
