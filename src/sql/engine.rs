//! What the two engines share (SPEC 37). A connection lives on one `sql-*`
//! thread; only its [`Canceller`] is used from another.

use std::sync::Arc;

use super::result::{DbError, Executed, RowSink};

/// Stops the statement in flight, from any thread. It may block briefly
/// (PostgreSQL opens a second connection).
pub type Canceller = Arc<dyn Fn() + Send + Sync>;

pub trait Engine {
    /// Runs one statement, streaming its rows into `sink`.
    fn execute(&mut self, sql: &str, sink: &mut dyn RowSink) -> Result<Executed, DbError>;
    /// A `BEGIN` of the user is still open.
    fn in_transaction(&self) -> bool;
    /// Lifts the read-only mode of a production connection.
    fn unlock_writes(&mut self) -> Result<(), DbError>;
    /// The children of one node of the schema tree.
    fn schema(&mut self, path: &SchemaPath) -> Result<Vec<SchemaItem>, DbError>;
    /// «PostgreSQL 16.2», «SQLite 3.46.0».
    fn version(&mut self) -> Result<String, DbError>;
    fn canceller(&self) -> Canceller;
}

/// Which node of the tree is being opened.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SchemaPath {
    /// The connection: PostgreSQL's schemas, or SQLite's tables and views.
    Root,
    /// The tables and views of a PostgreSQL schema.
    Schema(String),
    /// The columns of a table or view.
    Table {
        schema: Option<String>,
        name: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Schema,
    /// A schema of the system (`pg_catalog`, `information_schema`).
    SystemSchema,
    Table,
    View,
    Column,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaItem {
    pub name: String,
    pub kind: ItemKind,
    /// Columns only.
    pub type_name: String,
    pub not_null: bool,
    pub primary_key: bool,
}

impl SchemaItem {
    pub fn new(name: impl Into<String>, kind: ItemKind) -> Self {
        Self {
            name: name.into(),
            kind,
            type_name: String::new(),
            not_null: false,
            primary_key: false,
        }
    }
}

/// Words that must be quoted to be used as a name.
const RESERVED: &[&str] = &[
    "all",
    "and",
    "any",
    "as",
    "asc",
    "between",
    "both",
    "by",
    "case",
    "cast",
    "check",
    "collate",
    "column",
    "constraint",
    "create",
    "cross",
    "default",
    "delete",
    "desc",
    "distinct",
    "do",
    "else",
    "end",
    "except",
    "false",
    "fetch",
    "for",
    "foreign",
    "from",
    "full",
    "grant",
    "group",
    "having",
    "in",
    "index",
    "inner",
    "insert",
    "intersect",
    "into",
    "is",
    "join",
    "left",
    "like",
    "limit",
    "natural",
    "not",
    "null",
    "offset",
    "on",
    "only",
    "or",
    "order",
    "outer",
    "primary",
    "references",
    "returning",
    "right",
    "select",
    "set",
    "some",
    "table",
    "then",
    "to",
    "trailing",
    "true",
    "union",
    "unique",
    "update",
    "user",
    "using",
    "values",
    "when",
    "where",
    "window",
    "with",
];

/// `name` as an identifier, quoted only when it needs it.
pub fn quote_ident(name: &str) -> String {
    let plain = name
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_lowercase() || b == b'_')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && !RESERVED.contains(&name);
    if plain {
        name.to_owned()
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

/// `schema.name`, each part quoted as needed.
pub fn qualified(schema: Option<&str>, name: &str) -> String {
    match schema {
        Some(schema) => format!("{}.{}", quote_ident(schema), quote_ident(name)),
        None => quote_ident(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_quoted_when_needed() {
        assert_eq!(quote_ident("orders_2"), "orders_2");
        assert_eq!(quote_ident("Orders"), "\"Orders\"");
        assert_eq!(quote_ident("user"), "\"user\"");
        assert_eq!(quote_ident("2x"), "\"2x\"");
        assert_eq!(quote_ident("a\"b"), "\"a\"\"b\"");
        assert_eq!(qualified(Some("public"), "My Table"), "public.\"My Table\"");
    }
}
