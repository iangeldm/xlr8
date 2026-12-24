use std::sync::atomic::AtomicBool;

use super::super::engine::{SearchQuery, compile, search_bytes};
use super::super::template::Template;
use super::*;

/// The edit of `path` that replaces what `query` finds with `text`, keeping
/// the matches `keep` says.
fn file_edit(
    path: &Path,
    query: &str,
    regex: bool,
    text: &str,
    keep: impl Fn(usize) -> bool,
) -> FileEdit {
    let pattern = compile(&SearchQuery {
        text: query.to_owned(),
        regex,
        ..SearchQuery::default()
    })
    .expect("pattern");
    let content = std::fs::read(path).expect("read");
    let template = Template {
        text: text.to_owned(),
        regex,
        names: pattern
            .regex
            .capture_names()
            .map(|n| n.map(str::to_owned))
            .collect(),
    };
    let mut replace = Vec::new();
    let mut kept = Vec::new();
    for (i, found) in search_bytes(&pattern, &content, &AtomicBool::new(false))
        .into_iter()
        .enumerate()
    {
        if keep(i) {
            kept.push(found);
        } else {
            replace.push((found.range, found.groups));
        }
    }
    FileEdit {
        path: path.to_path_buf(),
        rel: "f".to_owned(),
        hash: content_hash(&content),
        replace,
        template,
        kept,
    }
}

fn temp(tag: &str, content: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("xlr8-replace-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    std::fs::write(&path, content).expect("write");
    path
}

#[test]
fn crlf_bom_and_bytes_that_are_not_utf8_stay() {
    let content = b"\xEF\xBB\xBFfoo \xFF foo\r\nfoo\r\n";
    let path = temp("bytes", content);
    let report = write(vec![file_edit(&path, "foo", false, "quux$", |_| false)]);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    assert_eq!(
        std::fs::read(&path).expect("read"),
        b"\xEF\xBB\xBFquux$ \xFF quux$\r\nquux$\r\n"
    );
    assert_eq!(restore(report.undo).files, 1);
    assert_eq!(std::fs::read(&path).expect("read"), content);
    let _ = std::fs::remove_file(path);
}

#[test]
fn groups_by_number_and_name() {
    let path = temp("groups", b"key=value");
    write(vec![file_edit(
        &path,
        r"(?P<k>\w+)=(\w+)",
        true,
        "$2=${k} $$ $0 $9|$ ",
        |_| false,
    )]);
    assert_eq!(
        std::fs::read_to_string(&path).expect("read"),
        "value=key $ key=value |$ "
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_changed_file_is_not_touched_nor_restored() {
    let path = temp("changed", b"a a");
    let edit = file_edit(&path, "a", false, "b", |_| false);
    std::fs::write(&path, b"a a!").expect("write");
    let report = write(vec![edit]);
    assert_eq!(report.skipped, [("f".to_owned(), CHANGED.to_owned())]);
    assert_eq!(std::fs::read(&path).expect("read"), b"a a!");

    let report = write(vec![file_edit(&path, "a", false, "b", |_| false)]);
    std::fs::write(&path, b"mine").expect("write");
    let restored = restore(report.undo);
    assert_eq!(restored.files, 0);
    assert_eq!(restored.skipped[0].1, CHANGED_AFTER);
    assert_eq!(std::fs::read(&path).expect("read"), b"mine");
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_file_without_permission_does_not_stop_the_others() {
    let locked = temp("locked", b"a");
    let open = temp("open", b"a");
    let edits = vec![
        file_edit(&locked, "a", false, "b", |_| false),
        file_edit(&open, "a", false, "b", |_| false),
    ];
    let mut perms = std::fs::metadata(&locked).expect("meta").permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&locked, perms.clone()).expect("readonly");
    let report = write(edits);
    assert_eq!(report.skipped.len(), 1);
    assert_eq!(report.written.len(), 1);
    assert_eq!(std::fs::read(&locked).expect("read"), b"a");
    assert_eq!(std::fs::read(&open).expect("read"), b"b");
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    let _ = std::fs::set_permissions(&locked, perms);
    let _ = std::fs::remove_file(locked);
    let _ = std::fs::remove_file(open);
}

#[test]
fn the_matches_left_out_move_with_the_text() {
    let path = temp("kept", b"x x x\nx");
    let report = write(vec![file_edit(&path, "x", false, "long", |i| i % 2 == 1)]);
    let new = std::fs::read(&path).expect("read");
    assert_eq!(new, b"long x long\nx");
    let written = &report.written[0];
    assert_eq!(written.replaced, 2);
    assert_eq!(written.hash, content_hash(&new));
    for found in &written.kept {
        assert_eq!(
            &new[found.range.start as usize..found.range.end as usize],
            b"x"
        );
    }
    assert_eq!(written.kept[0].col, 5);
    assert_eq!(&*written.kept[0].text, "long x long");
    assert_eq!(written.kept[1].line, 2);
    let _ = std::fs::remove_file(path);
}

#[test]
fn edits_become_positions_of_the_lines_of_a_buffer() {
    let content = b"\xEF\xBB\xBFab\r\ncd x\r\nx";
    let edits: Vec<Edit> = vec![(4..5, b"Y".to_vec().into()), (10..11, b"Z".to_vec().into())];
    let got = buffer_edits(content, &edits);
    // «b» is at line 0, column 1; the first «x» is at line 1, column 3.
    assert_eq!(
        got[0],
        (CursorPos::new(0, 1), CursorPos::new(0, 2), "Y".into())
    );
    assert_eq!(
        got[1],
        (CursorPos::new(1, 3), CursorPos::new(1, 4), "Z".into())
    );
}

#[test]
fn a_file_in_windows_1252_gets_no_utf8() {
    let content = b"ma\xF1ana hoy\r\n";
    let path = temp("latin", content);
    let report = write(vec![file_edit(&path, "hoy", false, "a\u{f1}o", |_| false)]);
    assert!(report.skipped.is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), b"ma\xF1ana a\xF1o\r\n");
    assert_eq!(restore(report.undo).files, 1);
    assert_eq!(std::fs::read(&path).unwrap(), content);

    // What does not fit leaves the file alone.
    let report = write(vec![file_edit(&path, "hoy", false, "\u{1F680}", |_| false)]);
    assert_eq!((report.written.len(), report.skipped.len()), (0, 1));
    assert_eq!(std::fs::read(&path).unwrap(), content);
    let _ = std::fs::remove_file(&path);
}
