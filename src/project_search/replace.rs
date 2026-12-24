//! Replacing matches in the files (SPEC 35): what the new text is, writing it
//! only over the content that was searched, and putting it back.

use std::ops::Range;
use std::path::{Path, PathBuf};

use super::engine::{LineMatch, content_hash, excerpt};
use super::template::Template;
use crate::files::code_buffer::{CursorPos, Encoding, to_windows_1252};
use crate::files::ops::write_file_atomic;

/// The reason a file that is no longer as searched is left alone.
pub const CHANGED: &str = "Changed since the search";
/// The reason **Undo Replace** leaves a file alone.
pub const CHANGED_AFTER: &str = "Changed after the replace";

/// Bytes of a file and what goes there instead.
pub type Edit = (Range<u32>, Box<[u8]>);

/// `content` with `edits` (in order, not overlapping) applied, and the edits
/// that undo them. `None`: an edit does not fit the content.
pub fn apply(content: &[u8], edits: &[Edit]) -> Option<(Vec<u8>, Vec<Edit>)> {
    let mut out = Vec::with_capacity(content.len());
    let mut undo = Vec::with_capacity(edits.len());
    let mut done = 0;
    for (range, new) in edits {
        let (start, end) = (range.start as usize, range.end as usize);
        if start < done || end < start || end > content.len() {
            return None;
        }
        out.extend_from_slice(&content[done..start]);
        let at = u32::try_from(out.len()).ok()?;
        out.extend_from_slice(new);
        let to = u32::try_from(out.len()).ok()?;
        undo.push((at..to, content[start..end].into()));
        done = end;
    }
    out.extend_from_slice(&content[done..]);
    Some((out, undo))
}

/// Moves the matches that were not replaced to where they are in `new`, the
/// content after `edits`.
pub fn shift(kept: &mut [LineMatch], edits: &[Edit], new: &[u8]) {
    let bom = if new.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let mut delta = 0i64;
    let mut next = 0;
    for found in kept {
        while let Some((range, text)) = edits.get(next)
            && range.end <= found.range.start
        {
            delta += text.len() as i64 - i64::from(range.end - range.start);
            next += 1;
        }
        let len = found.range.end - found.range.start;
        let start = u32::try_from(i64::from(found.range.start) + delta).unwrap_or(0);
        found.range = start..start + len;
        let (start, end) = (start as usize, (start + len) as usize);
        if end > new.len() {
            continue;
        }
        let from = memchr::memrchr2(b'\n', b'\r', &new[..start]).map_or(bom, |i| i + 1);
        let to = memchr::memchr2(b'\n', b'\r', &new[end..]).map_or(new.len(), |i| end + i);
        found.col = u32::try_from(start - from).unwrap_or(u32::MAX);
        (found.text, found.highlight) = excerpt(&new[from..to], start - from..end - from);
    }
}

/// A match to replace: its bytes and the groups of the expression.
pub type Target = (Range<u32>, Box<[Box<str>]>);

/// A file to write.
#[derive(Debug, Clone)]
pub struct FileEdit {
    pub path: PathBuf,
    /// As the results name it.
    pub rel: String,
    /// Of the content that was searched.
    pub hash: u64,
    pub replace: Vec<Target>,
    pub template: Template,
    /// The file's matches that stay in the list.
    pub kept: Vec<LineMatch>,
}

/// A written file: its hash now and its kept matches, moved.
#[derive(Debug, Clone)]
pub struct Written {
    pub rel: String,
    pub hash: u64,
    pub replaced: usize,
    pub kept: Vec<LineMatch>,
    /// Replaced in the editor's tab, which is not saved.
    pub unsaved: bool,
}

/// What **Undo Replace** needs: per file, the hash after writing and what
/// each edit replaced.
#[derive(Debug, Clone, Default)]
pub struct ReplaceUndo {
    pub files: Vec<(PathBuf, u64, Vec<Edit>)>,
}

/// What a replacement did.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub written: Vec<Written>,
    /// Files left alone, and why.
    pub skipped: Vec<(String, String)>,
    pub undo: ReplaceUndo,
}

/// Writes each file that still has the content that was searched. A file
/// that cannot be written does not stop the others.
pub fn write(files: Vec<FileEdit>) -> Report {
    let mut report = Report::default();
    for mut file in files {
        match write_one(&file.path, file.hash, |content| {
            in_its_encoding(build_edits(&file, content), content)
        }) {
            Ok((new, edits, undo)) => {
                shift(&mut file.kept, &edits, &new);
                let hash = content_hash(&new);
                report.undo.files.push((file.path, hash, undo));
                report.written.push(Written {
                    rel: file.rel,
                    hash,
                    replaced: edits.len(),
                    kept: file.kept,
                    unsaved: false,
                });
            }
            Err(reason) => report.skipped.push((file.rel, reason)),
        }
    }
    report
}

/// The edits that replace the matches of `file` in `content`.
pub fn build_edits(file: &FileEdit, content: &[u8]) -> Vec<Edit> {
    file.replace
        .iter()
        .map(|(range, groups)| {
            let old = content
                .get(range.start as usize..range.end as usize)
                .unwrap_or_default();
            let new = file.template.expand(&String::from_utf8_lossy(old), groups);
            (range.clone(), new.into_bytes().into())
        })
        .collect()
}

/// `edits` as they are written in a file that holds `content`: a file in
/// Windows-1252 gets no UTF-8 in the middle.
fn in_its_encoding(edits: Vec<Edit>, content: &[u8]) -> Result<Vec<Edit>, String> {
    let ascii = edits.iter().all(|(_, new)| new.is_ascii());
    if ascii || Encoding::of(content) != Encoding::Windows1252 {
        return Ok(edits);
    }
    let convert = |(range, new): Edit| {
        let bytes = to_windows_1252(&String::from_utf8_lossy(&new))?;
        Some((range, bytes.into()))
    };
    let converted: Option<Vec<Edit>> = edits.into_iter().map(convert).collect();
    converted.ok_or_else(|| "The new text does not fit in Windows-1252".to_owned())
}

/// `edits` of `content` as positions in a buffer of its lines (line and byte
/// in the line), for a file open in the editor with unsaved changes.
pub fn buffer_edits(content: &[u8], edits: &[Edit]) -> Vec<(CursorPos, CursorPos, String)> {
    let bom = if content.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let starts: Vec<usize> = super::engine::lines(&content[bom..])
        .map(|(offset, _)| offset + bom)
        .collect();
    let at = |offset: u32| {
        let offset = offset as usize;
        let line = starts.partition_point(|&s| s <= offset).saturating_sub(1);
        CursorPos::new(line, offset - starts.get(line).copied().unwrap_or(0))
    };
    edits
        .iter()
        .map(|(range, new)| {
            (
                at(range.start),
                at(range.end),
                String::from_utf8_lossy(new).into_owned(),
            )
        })
        .collect()
}

/// The new content of a file, the edits made and the edits that undo them.
type Done = (Vec<u8>, Vec<Edit>, Vec<Edit>);

/// Reads `path`, checks it is the content that was searched, applies the
/// edits `edit` makes of it and writes it atomically. The new content and
/// the edits that were made and that undo them.
fn write_one(
    path: &Path,
    hash: u64,
    edit: impl FnOnce(&[u8]) -> Result<Vec<Edit>, String>,
) -> Result<Done, String> {
    let content = std::fs::read(path).map_err(|err| err.to_string())?;
    if content_hash(&content) != hash {
        return Err(CHANGED.to_owned());
    }
    // A read-only file would be replaced by the rename.
    if std::fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) {
        return Err("No permission to write".to_owned());
    }
    let edits = edit(&content)?;
    let (new, undo) = apply(&content, &edits).ok_or_else(|| CHANGED.to_owned())?;
    write_file_atomic(path, &new)?;
    Ok((new, edits, undo))
}

/// What **Undo Replace** did.
#[derive(Debug, Clone, Default)]
pub struct Restored {
    pub files: usize,
    pub skipped: Vec<(String, String)>,
}

/// Puts back the files of `undo` that nothing changed since.
pub fn restore(undo: ReplaceUndo) -> Restored {
    let mut out = Restored::default();
    for (path, hash, edits) in undo.files {
        match write_one(&path, hash, |_| Ok(edits)) {
            Ok(_) => out.files += 1,
            Err(reason) => {
                let reason = if reason == CHANGED {
                    CHANGED_AFTER.to_owned()
                } else {
                    reason
                };
                out.skipped.push((path.display().to_string(), reason));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
