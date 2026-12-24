//! Splits a script into statements on the `;` that are outside strings,
//! quoted names, comments and dollar quoting, and finds the one under the
//! cursor (SPEC 37). It decides what is sent, never what is allowed.

use std::ops::Range;

/// The statements of `sql`: each range starts at its first meaningful byte and
/// ends after its last one, without the `;`. Comment-only pieces are left out.
pub fn statements(sql: &str) -> Vec<Range<usize>> {
    scan(sql).into_iter().map(|s| s.code).collect()
}

/// The statement the cursor (a byte offset) is on: the one it is inside of,
/// else the one that just ended on its line, else the next one, else the last.
pub fn statement_at(sql: &str, cursor: usize) -> Option<Range<usize>> {
    let found = scan(sql);
    let cursor = cursor.min(sql.len());
    for (i, piece) in found.iter().enumerate() {
        if cursor < piece.code.start {
            // Before this one: still on the line where the previous ended?
            if let Some(previous) = i.checked_sub(1).map(|p| &found[p])
                && !sql.as_bytes()[previous.end..cursor.max(previous.end)].contains(&b'\n')
            {
                return Some(previous.code.clone());
            }
            return Some(piece.code.clone());
        }
        if cursor <= piece.end {
            return Some(piece.code.clone());
        }
    }
    found.last().map(|p| p.code.clone())
}

/// Whether the statement has `PASSWORD` as a word of its own, outside the
/// comments: such a statement is not written to the history.
pub fn mentions_password(sql: &str) -> bool {
    words(sql).any(|w| w.eq_ignore_ascii_case("password"))
}

/// The first keyword, upper case, after blanks, comments and `(`.
pub fn first_keyword(sql: &str) -> String {
    words(sql).next().unwrap_or_default().to_ascii_uppercase()
}

/// Whether cancelling the statement halfway cannot lose a write: a plain
/// read. Used to stop a PostgreSQL query at the row limit.
pub fn is_plain_read(sql: &str) -> bool {
    match first_keyword(sql).as_str() {
        "SELECT" | "VALUES" | "TABLE" => true,
        "WITH" => !words(sql).any(|w| {
            ["insert", "update", "delete", "merge"]
                .iter()
                .any(|k| w.eq_ignore_ascii_case(k))
        }),
        _ => false,
    }
}

/// The words of `sql` outside comments, strings included (a quoted
/// `'password'` also counts, which errs on the safe side).
fn words(sql: &str) -> impl Iterator<Item = &str> {
    let bytes = sql.as_bytes();
    let mut i = 0;
    std::iter::from_fn(move || {
        while i < bytes.len() {
            if let Some(end) = comment_end(bytes, i) {
                i = end;
            } else if is_word(bytes[i]) {
                let start = i;
                while i < bytes.len() && is_word(bytes[i]) {
                    i += 1;
                }
                return Some(&sql[start..i]);
            } else {
                i += 1;
            }
        }
        None
    })
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

#[derive(Debug)]
struct Piece {
    code: Range<usize>,
    /// After the terminating `;`, or the end of the code without one.
    end: usize,
}

/// The end of the comment that starts at `i`, if one does.
fn comment_end(bytes: &[u8], i: usize) -> Option<usize> {
    match (bytes[i], bytes.get(i + 1)) {
        (b'-', Some(b'-')) => Some(
            bytes[i..]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(bytes.len(), |n| i + n),
        ),
        (b'/', Some(b'*')) => {
            // PostgreSQL nests block comments.
            let mut depth = 0;
            let mut j = i;
            while j < bytes.len() {
                match (bytes[j], bytes.get(j + 1)) {
                    (b'/', Some(b'*')) => {
                        depth += 1;
                        j += 2;
                    }
                    (b'*', Some(b'/')) => {
                        depth -= 1;
                        j += 2;
                        if depth == 0 {
                            return Some(j);
                        }
                    }
                    _ => j += 1,
                }
            }
            Some(bytes.len())
        }
        _ => None,
    }
}

/// The end of the quoted run that starts at `i` with `close`; a doubled
/// `close` stays inside, and so does `\x` with `escapes`.
fn quote_end(bytes: &[u8], i: usize, close: u8, escapes: bool) -> usize {
    let mut j = i + 1;
    while j < bytes.len() {
        if escapes && bytes[j] == b'\\' {
            j += 2;
        } else if bytes[j] != close {
            j += 1;
        } else if bytes.get(j + 1) == Some(&close) {
            j += 2;
        } else {
            return j + 1;
        }
    }
    bytes.len()
}

/// The end of the `$tag$ … $tag$` that starts at `i`, if one does.
fn dollar_end(bytes: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < bytes.len() && is_word(bytes[j]) {
        // `$1` is a parameter, not a tag.
        if j == i + 1 && bytes[j].is_ascii_digit() {
            return None;
        }
        j += 1;
    }
    if bytes.get(j) != Some(&b'$') {
        return None;
    }
    let tag = &bytes[i..=j];
    let body = j + 1;
    Some(
        bytes[body..]
            .windows(tag.len())
            .position(|w| w == tag)
            .map_or(bytes.len(), |n| body + n + tag.len()),
    )
}

fn scan(sql: &str) -> Vec<Piece> {
    let bytes = sql.as_bytes();
    let mut pieces = Vec::new();
    let mut start: Option<usize> = None;
    let mut last = 0;
    // The body of `CREATE TRIGGER … BEGIN … END` has its own `;`.
    let mut head: Vec<String> = Vec::new();
    let mut depth = 0u32;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if let Some(end) = comment_end(bytes, i) {
            i = end;
            continue;
        }
        if b == b';' && depth == 0 {
            if let Some(start) = start.take() {
                pieces.push(Piece {
                    code: start..last,
                    end: i + 1,
                });
            }
            head.clear();
            i += 1;
            continue;
        }
        start.get_or_insert(i);
        let end = match b {
            b'\'' => {
                let escapes = i > 0
                    && matches!(bytes[i - 1], b'e' | b'E')
                    && (i < 2 || !is_word(bytes[i - 2]));
                quote_end(bytes, i, b'\'', escapes)
            }
            b'"' | b'`' => quote_end(bytes, i, b, false),
            // `[a name]` of SQLite, or an array: `]]` closes two.
            b'[' => memchr::memchr(b']', &bytes[i..]).map_or(bytes.len(), |n| i + n + 1),
            b'$' => dollar_end(bytes, i).unwrap_or(i + 1),
            _ if is_word(b) => {
                let mut j = i + 1;
                while j < bytes.len() && is_word(bytes[j]) {
                    j += 1;
                }
                let word = sql[i..j].to_ascii_uppercase();
                if head.len() < 4 {
                    head.push(word.clone());
                }
                let trigger = head.first().is_some_and(|w| w == "CREATE")
                    && head.iter().any(|w| w == "TRIGGER");
                if trigger {
                    match word.as_str() {
                        // PostgreSQL's triggers call a function: no body.
                        "BEGIN" | "CASE" => depth += 1,
                        "END" => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                }
                j
            }
            _ => i + 1,
        };
        i = end.min(bytes.len());
        last = i;
    }
    if let Some(start) = start {
        pieces.push(Piece {
            code: start..last,
            end: last,
        });
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(sql: &str) -> Vec<&str> {
        statements(sql).into_iter().map(|r| &sql[r]).collect()
    }

    #[test]
    fn semicolons_inside_quotes_are_kept() {
        assert_eq!(
            split("select 'a;b'; select \"c;d\"; select 'it''s;'; select E'\\';';"),
            [
                "select 'a;b'",
                "select \"c;d\"",
                "select 'it''s;'",
                "select E'\\';'"
            ]
        );
        assert_eq!(split("select [a;b], `c;d`"), ["select [a;b], `c;d`"]);
        assert_eq!(
            split("select array[[1,2],[3,4]]; select a[b[1]]; select 2"),
            ["select array[[1,2],[3,4]]", "select a[b[1]]", "select 2"]
        );
    }

    #[test]
    fn dollar_quoting_and_comments() {
        let function = "create function f() returns int as $$ select 1; $$ language sql";
        assert_eq!(split(&format!("{function}; select 2"))[0], function);
        assert_eq!(
            split("do $body$ begin; $x$ end $body$; select $1"),
            ["do $body$ begin; $x$ end $body$", "select $1"]
        );
        assert_eq!(
            split("-- a;\nselect 1 /* b; /* c; */ ; */; -- d;"),
            ["select 1"]
        );
        assert!(split("  -- nothing\n;;  ").is_empty());
    }

    #[test]
    fn sqlite_triggers_keep_their_body() {
        let trigger = "create trigger t after insert on a begin \
                       update b set n = case when 1 then 2 end; delete from c; end";
        assert_eq!(
            split(&format!("{trigger}; select 1")),
            [trigger, "select 1"]
        );
    }

    #[test]
    fn statement_under_the_cursor() {
        let sql = "select 1;\nselect 2;\n\n\nselect 3; ";
        let at = |cursor| &sql[statement_at(sql, cursor).expect("statement")];
        assert_eq!(at(0), "select 1");
        assert_eq!(at(9), "select 1", "right after the `;`");
        assert_eq!(at(14), "select 2");
        assert_eq!(at(21), "select 3", "a blank line goes to the next one");
        assert_eq!(at(sql.len()), "select 3");
        assert_eq!(statement_at("  -- x", 3), None);
    }

    #[test]
    fn password_and_reads() {
        assert!(mentions_password("ALTER ROLE x PASSWORD 'y'"));
        assert!(mentions_password("create user u with password 'y'"));
        assert!(!mentions_password(
            "select password_hash from users -- password"
        ));
        assert!(is_plain_read("  /* c */ (select 1)"));
        assert!(is_plain_read("with a as (select 1) select * from a"));
        assert!(!is_plain_read(
            "with a as (delete from t returning *) select * from a"
        ));
        assert!(!is_plain_read("update t set a = 1 returning *"));
    }
}
