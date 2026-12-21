//! What a query returns (SPEC 37): the rows as they stream in, and the one
//! block of text that keeps the shown ones.

/// Longest cell kept in memory, in bytes.
pub const MAX_CELL_BYTES: usize = 64 * 1024;
/// Most text a result keeps.
pub const MAX_TEXT_BYTES: usize = 64 * 1024 * 1024;
/// The length that marks a `NULL` cell.
const NULL: u32 = u32::MAX;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    /// The engine's type name; empty when it has none (SQLite expressions).
    pub type_name: String,
}

/// One value of a row as the engine hands it over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cell<'a> {
    Null,
    Text(&'a str),
    /// Text that JSON writes without quotes.
    Number(&'a str),
    Blob(&'a [u8]),
}

/// What the sink wants after a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    More,
    /// Enough: the engine stops reading.
    Stop,
}

/// Where the rows of a statement go, one at a time.
pub trait RowSink {
    fn columns(&mut self, columns: Vec<Column>) -> Result<(), String>;
    fn row(&mut self, cells: &[Cell<'_>]) -> Result<Flow, String>;
}

/// The rows of a result, without one `String` per cell.
#[derive(Debug, Default, Clone)]
pub struct ResultSet {
    pub columns: Vec<Column>,
    /// All cell text back to back.
    text: String,
    /// Per cell: start in `text` and length; `u32::MAX` length = `NULL`.
    cells: Vec<(u32, u32)>,
    /// There were more rows than were kept.
    pub truncated: bool,
    /// It stopped at [`MAX_TEXT_BYTES`].
    pub too_large: bool,
}

impl ResultSet {
    pub fn rows(&self) -> usize {
        self.cells.len() / self.columns.len().max(1)
    }

    /// The text of a cell; `None` for `NULL` (or out of range).
    pub fn cell(&self, row: usize, column: usize) -> Option<&str> {
        if column >= self.columns.len() {
            return None;
        }
        let &(start, len) = self.cells.get(row * self.columns.len() + column)?;
        if len == NULL {
            return None;
        }
        self.text.get(start as usize..(start + len) as usize)
    }

    /// Bytes the result holds on to.
    pub fn memory_bytes(&self) -> usize {
        self.text.capacity() + self.cells.capacity() * std::mem::size_of::<(u32, u32)>()
    }

    fn push(&mut self, cell: Cell<'_>) {
        let start = self.text.len() as u32;
        match cell {
            Cell::Null => {
                self.cells.push((start, NULL));
                return;
            }
            Cell::Text(text) | Cell::Number(text) => {
                if text.len() > MAX_CELL_BYTES {
                    let mut end = MAX_CELL_BYTES;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    self.text.push_str(&text[..end]);
                    self.text.push('…');
                } else {
                    self.text.push_str(text);
                }
            }
            Cell::Blob(bytes) => {
                self.text.push_str(&blob_label(bytes.len()));
            }
        }
        self.cells.push((start, self.text.len() as u32 - start));
    }
}

/// How a binary value shows.
pub fn blob_label(len: usize) -> String {
    format!("<blob {len} bytes>")
}

/// Keeps up to `max_rows` rows.
#[derive(Debug)]
pub struct Collect {
    pub set: ResultSet,
    max_rows: usize,
    /// Columns arrived: the statement returns rows.
    pub returns_rows: bool,
}

impl Collect {
    pub fn new(max_rows: usize) -> Self {
        Self {
            set: ResultSet::default(),
            max_rows,
            returns_rows: false,
        }
    }

    pub fn finish(mut self) -> ResultSet {
        self.set.text.shrink_to_fit();
        self.set.cells.shrink_to_fit();
        self.set
    }
}

impl RowSink for Collect {
    fn columns(&mut self, columns: Vec<Column>) -> Result<(), String> {
        self.returns_rows = true;
        self.set.columns = columns;
        Ok(())
    }

    fn row(&mut self, cells: &[Cell<'_>]) -> Result<Flow, String> {
        if self.set.rows() >= self.max_rows {
            self.set.truncated = true;
            return Ok(Flow::Stop);
        }
        if self.set.text.len() >= MAX_TEXT_BYTES {
            self.set.truncated = true;
            self.set.too_large = true;
            return Ok(Flow::Stop);
        }
        for &cell in cells {
            self.set.push(cell);
        }
        Ok(Flow::More)
    }
}

/// An error of the engine or of the connection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DbError {
    pub message: String,
    /// PostgreSQL's `SQLSTATE`.
    pub code: Option<String>,
    /// 1-based character of the statement the error points at.
    pub position: Option<u32>,
    /// The connection is gone: the next run opens another.
    pub lost: bool,
}

impl DbError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }

    pub fn lost(message: impl Into<String>) -> Self {
        Self {
            lost: true,
            ..Self::new(message)
        }
    }
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.code {
            Some(code) => write!(f, "{} (SQLSTATE {code})", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl From<String> for DbError {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

/// How one statement ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Executed {
    /// Rows changed, for statements that return none; `None`: just «OK».
    pub affected: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(n: usize) -> Vec<Column> {
        (0..n)
            .map(|i| Column {
                name: format!("c{i}"),
                type_name: "text".into(),
            })
            .collect()
    }

    #[test]
    fn cells_nulls_blobs_and_the_row_limit() {
        let mut collect = Collect::new(2);
        collect.columns(columns(3)).expect("columns");
        let row = [Cell::Null, Cell::Text("NULL"), Cell::Blob(&[1, 2, 3])];
        assert_eq!(collect.row(&row), Ok(Flow::More));
        assert_eq!(collect.row(&row), Ok(Flow::More));
        assert_eq!(collect.row(&row), Ok(Flow::Stop));
        let set = collect.finish();
        assert_eq!(set.rows(), 2);
        assert!(set.truncated);
        assert_eq!(set.cell(1, 0), None);
        assert_eq!(set.cell(1, 1), Some("NULL"));
        assert_eq!(set.cell(1, 2), Some("<blob 3 bytes>"));
        assert_eq!(set.cell(2, 0), None);
    }

    #[test]
    fn huge_cells_are_cut_on_a_character() {
        let mut collect = Collect::new(1);
        collect.columns(columns(1)).expect("columns");
        let long = "é".repeat(MAX_CELL_BYTES);
        collect.row(&[Cell::Text(&long)]).expect("row");
        let kept = collect.finish().cell(0, 0).expect("cell").to_owned();
        assert!(kept.ends_with('…'));
        assert!(kept.len() <= MAX_CELL_BYTES + '…'.len_utf8());
    }

    #[test]
    fn ten_thousand_rows_stay_small() {
        let mut collect = Collect::new(10_000);
        collect.columns(columns(10)).expect("columns");
        let cells = [Cell::Text("12345678901234567890"); 10];
        for _ in 0..10_000 {
            collect.row(&cells).expect("row");
        }
        assert!(collect.finish().memory_bytes() <= 4 * 1024 * 1024);
    }
}
