//! Filesystem CRUD operations run on `fs-worker` (SPEC 18).
//!
//! Every operation validates paths before touching the disk:
//! - `create_file` and `create_dir` support nested relative paths and never
//!   overwrite an existing entry.
//! - `rename` handles case-only renames on case-insensitive filesystems and
//!   refuses to clobber a different existing entry or move a folder into
//!   itself.
//! - `duplicate` picks `name copy.ext`, `name copy 2.ext`, … and copies
//!   directories recursively without following symlinks into cycles.
//! - `move_path` canonicalizes source and destination to block cycles and
//!   name collisions before moving.
//! - `delete` sends entries to the OS trash by default (via `trash`) and
//!   supports explicit permanent deletion, without ever deleting a symlink's
//!   target or a filesystem root.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Prefix used on error messages when the OS trash cannot be accessed so the
/// UI can offer a confirmed permanent-delete fallback.
pub const TRASH_UNAVAILABLE_PREFIX: &str = "Trash unavailable: ";

/// Kind of filesystem CRUD operation executed by `fs-worker`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsOpKind {
    CreateFile,
    CreateDir,
    Rename,
    Duplicate,
    Move,
    /// A file or folder brought from outside, dropped on the tree.
    Import,
    Delete {
        to_trash: bool,
    },
}

/// Successful result of a filesystem CRUD operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsOpOutcome {
    /// Resulting path on disk (or the deleted path for [`FsOpKind::Delete`]).
    pub path: PathBuf,
    /// Previous path when an entry was renamed or moved.
    pub from: Option<PathBuf>,
    /// Whether the affected entry is a directory.
    pub is_dir: bool,
}

/// Whether `err` indicates that moving to the OS trash failed because the
/// trash is unavailable or inaccessible on this system.
pub fn is_trash_unavailable(err: &str) -> bool {
    err.starts_with(TRASH_UNAVAILABLE_PREFIX)
}

/// How the errors of an operation whose target exists start.
pub const ALREADY_EXISTS: &str = "Already exists";

/// Validates a user-entered relative path (e.g. `foo.rs` or `a/b/c.rs`) for
/// inline create/rename inputs. Rejects empty strings, root/prefix paths,
/// parent traversal (`..`), current-dir segments (`.`), NUL bytes, and
/// trailing slashes without a name.
pub fn validate_relative_path(input: &str) -> Result<PathBuf, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Name cannot be empty".to_owned());
    }
    if trimmed.contains('\0') {
        return Err("Name cannot contain NUL characters".to_owned());
    }
    let trimmed = trimmed.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return Err("Name cannot be empty".to_owned());
    }
    let mut out = PathBuf::new();
    for part in trimmed.split(['/', '\\']) {
        if part.is_empty() || part == "." || part == ".." {
            return Err("Invalid path segment".to_owned());
        }
        if part.contains(':') {
            return Err("Name cannot contain ':'".to_owned());
        }
        out.push(part);
    }
    if out.as_os_str().is_empty() {
        return Err("Name cannot be empty".to_owned());
    }
    Ok(out)
}

/// Validates a single entry name (no path separators) for inline rename.
pub fn validate_single_name(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Name cannot be empty".to_owned());
    }
    if trimmed == "." || trimmed == ".." {
        return Err("Invalid name".to_owned());
    }
    if trimmed.contains(['/', '\\', '\0']) {
        return Err("Name cannot contain path separators".to_owned());
    }
    Ok(trimmed.to_owned())
}

fn check_valid_target(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("Path cannot be empty".to_owned());
    }
    if path.parent().is_none() {
        return Err("Operation not allowed on a root path".to_owned());
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("Path cannot contain '..'".to_owned());
    }
    Ok(())
}

/// Creates a new empty file at `path`, creating intermediate parent folders
/// when needed (e.g. `foo/bar.rs`). Fails if `path` already exists.
pub fn create_file(path: &Path) -> Result<FsOpOutcome, String> {
    check_valid_target(path)?;
    if path.symlink_metadata().is_ok() {
        return Err(format!("Already exists: {}", display_name(path)));
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("Cannot create parent folder: {e}"))?;
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("Cannot create file: {e}"))?;
    Ok(FsOpOutcome {
        path: path.to_path_buf(),
        from: None,
        is_dir: false,
    })
}

/// Creates a new directory at `path`, creating intermediate parent folders
/// when needed. Fails if `path` already exists.
pub fn create_dir(path: &Path) -> Result<FsOpOutcome, String> {
    check_valid_target(path)?;
    if path.symlink_metadata().is_ok() {
        return Err(format!("Already exists: {}", display_name(path)));
    }
    fs::create_dir_all(path).map_err(|e| format!("Cannot create folder: {e}"))?;
    Ok(FsOpOutcome {
        path: path.to_path_buf(),
        from: None,
        is_dir: true,
    })
}

/// Renames `from` to `to`. Allows case-only renames in the same directory and
/// refuses collisions or moving a folder into itself.
pub fn rename(from: &Path, to: &Path) -> Result<FsOpOutcome, String> {
    check_valid_target(from)?;
    check_valid_target(to)?;
    let meta = from
        .symlink_metadata()
        .map_err(|e| format!("Source not found: {e}"))?;
    let is_dir = meta.file_type().is_dir();
    if from == to {
        return Ok(FsOpOutcome {
            path: to.to_path_buf(),
            from: Some(from.to_path_buf()),
            is_dir,
        });
    }
    let same_parent_case_only = from.parent() == to.parent()
        && from.file_name().zip(to.file_name()).is_some_and(|(a, b)| {
            a.to_string_lossy()
                .eq_ignore_ascii_case(&b.to_string_lossy())
        });
    if !same_parent_case_only && to.symlink_metadata().is_ok() {
        return Err(format!("Already exists: {}", display_name(to)));
    }
    if is_dir
        && let (Ok(from_canon), Some(to_parent)) = (fs::canonicalize(from), to.parent())
        && let Ok(parent_canon) = fs::canonicalize(to_parent)
        && (parent_canon == from_canon || parent_canon.starts_with(&from_canon))
    {
        return Err("Cannot move a folder into itself or one of its subfolders".to_owned());
    }
    fs::rename(from, to).map_err(|e| format!("Cannot rename: {e}"))?;
    Ok(FsOpOutcome {
        path: to.to_path_buf(),
        from: Some(from.to_path_buf()),
        is_dir,
    })
}

/// Duplicates `source` in its parent directory as `name copy.ext`,
/// `name copy 2.ext`, … (for folders: `name copy`, `name copy 2`, …).
pub fn duplicate(source: &Path) -> Result<FsOpOutcome, String> {
    check_valid_target(source)?;
    let meta = source
        .symlink_metadata()
        .map_err(|e| format!("Source not found: {e}"))?;
    let is_dir = meta.file_type().is_dir();
    let dest = next_copy_path(source, is_dir)?;
    if is_dir {
        copy_dir_recursive(source, &dest)?;
    } else {
        fs::copy(source, &dest).map_err(|e| format!("Cannot duplicate file: {e}"))?;
    }
    Ok(FsOpOutcome {
        path: dest,
        from: None,
        is_dir,
    })
}

/// Copies `source` (from anywhere) into `dest_dir`. Nothing is overwritten: a
/// taken name gets the `copy` suffix of [`duplicate`].
pub fn import(source: &Path, dest_dir: &Path) -> Result<FsOpOutcome, String> {
    let meta = fs::metadata(source).map_err(|e| format!("Source not found: {e}"))?;
    let is_dir = meta.is_dir();
    let name = source
        .file_name()
        .ok_or_else(|| "Source has no file name".to_owned())?;
    let dest_canon =
        fs::canonicalize(dest_dir).map_err(|e| format!("Destination folder not found: {e}"))?;
    if is_dir {
        let src_canon =
            fs::canonicalize(source).map_err(|e| format!("Cannot resolve source: {e}"))?;
        if dest_canon.starts_with(&src_canon) {
            return Err("Cannot copy a folder into itself".to_owned());
        }
    }
    let mut dest = dest_dir.join(name);
    if dest.symlink_metadata().is_ok() {
        dest = next_copy_path(&dest, is_dir)?;
    }
    if is_dir {
        copy_dir_recursive(source, &dest)?;
    } else {
        fs::copy(source, &dest).map_err(|e| format!("Cannot copy file: {e}"))?;
    }
    Ok(FsOpOutcome {
        path: dest,
        from: None,
        is_dir,
    })
}

/// Computes the first non-existing sibling copy path for `source`.
pub fn next_copy_path(source: &Path, is_dir: bool) -> Result<PathBuf, String> {
    let parent = source
        .parent()
        .ok_or_else(|| "Source has no parent folder".to_owned())?;
    let name = source
        .file_name()
        .ok_or_else(|| "Source has no file name".to_owned())?
        .to_string_lossy();
    let (stem, ext) = split_copy_name(&name, is_dir);
    for n in 1u32..10_000 {
        let candidate_name = match (n, ext) {
            (1, Some(e)) => format!("{stem} copy.{e}"),
            (1, None) => format!("{stem} copy"),
            (n, Some(e)) => format!("{stem} copy {n}.{e}"),
            (n, None) => format!("{stem} copy {n}"),
        };
        let candidate = parent.join(candidate_name);
        if candidate.symlink_metadata().is_err() {
            return Ok(candidate);
        }
    }
    Err("Too many copies exist in this folder".to_owned())
}

fn split_copy_name(name: &str, is_dir: bool) -> (&str, Option<&str>) {
    if is_dir {
        return (name, None);
    }
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => (stem, Some(ext)),
        _ => (name, None),
    }
}

/// Copies a folder. Links to folders and broken ones are not copied: answers
/// how many there were.
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<usize, String> {
    let mut left_out = 0;
    fs::create_dir(dst).map_err(|e| format!("Cannot create folder copy: {e}"))?;
    let entries = fs::read_dir(src).map_err(|e| format!("Cannot read folder: {e}"))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("Cannot read folder entry: {e}"))?;
        let file_type = entry
            .file_type()
            .map_err(|e| format!("Cannot inspect entry: {e}"))?;
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if file_type.is_symlink() {
            // Do not recurse into symlinks during folder duplication.
            if let Ok(target_meta) = fs::metadata(&from)
                && target_meta.is_file()
            {
                fs::copy(&from, &to).map_err(|e| format!("Cannot copy file: {e}"))?;
            } else {
                left_out += 1;
            }
        } else if file_type.is_dir() {
            left_out += copy_dir_recursive(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| format!("Cannot copy file: {e}"))?;
        }
    }
    Ok(left_out)
}

/// Moves `source` into `dest_dir`, preserving its file name. Validates
/// canonicalized paths to reject cycles (moving a folder into itself or a
/// descendant) and name collisions before touching the disk.
pub fn move_path(source: &Path, dest_dir: &Path) -> Result<FsOpOutcome, String> {
    check_valid_target(source)?;
    let src_meta = source
        .symlink_metadata()
        .map_err(|e| format!("Source not found: {e}"))?;
    let is_dir = src_meta.file_type().is_dir();
    let dst_meta =
        fs::metadata(dest_dir).map_err(|e| format!("Destination folder not found: {e}"))?;
    if !dst_meta.is_dir() {
        return Err("Destination is not a folder".to_owned());
    }
    let name = source
        .file_name()
        .ok_or_else(|| "Source has no file name".to_owned())?;
    let dest_canon =
        fs::canonicalize(dest_dir).map_err(|e| format!("Cannot resolve destination: {e}"))?;
    if let Some(src_parent) = source.parent()
        && let Ok(parent_canon) = fs::canonicalize(src_parent)
        && parent_canon == dest_canon
    {
        return Err("Item is already in that folder".to_owned());
    }
    if is_dir {
        let src_canon =
            fs::canonicalize(source).map_err(|e| format!("Cannot resolve source: {e}"))?;
        if dest_canon == src_canon || dest_canon.starts_with(&src_canon) {
            return Err("Cannot move a folder into itself or one of its subfolders".to_owned());
        }
    }
    let target = dest_dir.join(name);
    if target.symlink_metadata().is_ok() {
        return Err(format!(
            "Already exists in destination: {}",
            name.to_string_lossy()
        ));
    }
    if let Err(err) = fs::rename(source, &target) {
        // Fallback for cross-device moves (EXDEV / different volumes).
        let is_cross_device = err.kind() == std::io::ErrorKind::CrossesDevices;
        if !is_cross_device {
            return Err(format!("Cannot move: {err}"));
        }
        if is_dir {
            move_dir_by_copy(source, &target)?;
        } else {
            fs::copy(source, &target).map_err(|e| format!("Cannot copy across volumes: {e}"))?;
            fs::remove_file(source)
                .map_err(|e| format!("Moved copy created, but failed to remove source: {e}"))?;
        }
    }
    Ok(FsOpOutcome {
        path: target,
        from: Some(source.to_path_buf()),
        is_dir,
    })
}

/// Moves a folder to another volume. The original stays when it holds links
/// that were not copied: removing it would lose them.
fn move_dir_by_copy(source: &Path, target: &Path) -> Result<(), String> {
    match copy_dir_recursive(source, target)? {
        0 => fs::remove_dir_all(source)
            .map_err(|e| format!("Moved copy created, but failed to remove source: {e}")),
        n => Err(format!(
            "Copied without {n} links to folders; the original was kept"
        )),
    }
}

/// Deletes `path`, either moving it to the OS trash (`to_trash == true`) or
/// removing it permanently (`to_trash == false`). Never follows symlinks into
/// their targets and refuses root paths.
pub fn delete(path: &Path, to_trash: bool) -> Result<FsOpOutcome, String> {
    check_valid_target(path)?;
    let meta = path
        .symlink_metadata()
        .map_err(|e| format!("Path not found: {e}"))?;
    let is_dir = meta.file_type().is_dir();
    if to_trash {
        trash::delete(path).map_err(|e| format!("{TRASH_UNAVAILABLE_PREFIX}{e}"))?;
    } else if is_dir {
        fs::remove_dir_all(path).map_err(|e| format!("Cannot delete folder: {e}"))?;
    } else if let Err(err) = fs::remove_file(path) {
        // On Windows, a directory symlink must be removed with `remove_dir`.
        if meta.file_type().is_symlink() {
            fs::remove_dir(path).map_err(|e| format!("Cannot delete link: {e}"))?;
        } else {
            return Err(format!("Cannot delete file: {err}"));
        }
    }
    Ok(FsOpOutcome {
        path: path.to_path_buf(),
        from: None,
        is_dir,
    })
}

/// Writes `bytes` atomically to `path` by writing to a temporary sibling file
/// in the same directory and renaming it into place (SPEC 18). Creates parent
/// folders if missing (supports saving a file that was deleted on disk) and
/// preserves existing file permissions on Unix. Returns the resulting file's
/// `mtime` when available.
pub fn write_file_atomic(path: &Path, bytes: &[u8]) -> Result<Option<SystemTime>, String> {
    replace_file(path, |mut file| {
        file.write_all(bytes)
            .map_err(|err| format!("Cannot write file: {err}"))
    })?;
    Ok(fs::metadata(path).ok().and_then(|m| m.modified().ok()))
}

/// Gives `write` a temporary file next to `path` that takes its place once
/// `write` ends well. Otherwise what `path` held stays as it was.
pub fn replace_file<T, E: From<String>>(
    path: &Path,
    write: impl FnOnce(&File) -> Result<T, E>,
) -> Result<T, E> {
    check_valid_target(path)?;
    // A link keeps pointing at the file it shares.
    let target = path
        .symlink_metadata()
        .is_ok_and(|meta| meta.file_type().is_symlink())
        .then(|| fs::canonicalize(path).ok())
        .flatten();
    let path = target.as_deref().unwrap_or(path);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "Target file has no parent folder".to_owned())?;
    if !parent.exists() {
        fs::create_dir_all(parent).map_err(|e| format!("Cannot create parent folder: {e}"))?;
    }
    let existing_perms = fs::metadata(path).ok().map(|m| m.permissions());
    let (tmp_path, tmp_file) = temporary_in(parent)?;
    let written = write(&tmp_file).and_then(|done| {
        tmp_file
            .sync_data()
            .map_err(|err| format!("Cannot write file: {err}"))?;
        Ok(done)
    });
    drop(tmp_file);
    let replaced = written.and_then(|done| {
        if let Some(perms) = existing_perms {
            let _ = fs::set_permissions(&tmp_path, perms);
        }
        fs::rename(&tmp_path, path).map_err(|err| format!("Cannot replace target file: {err}"))?;
        Ok(done)
    });
    if replaced.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    replaced
}

/// A new file of ours in `folder`.
fn temporary_in(folder: &Path) -> Result<(PathBuf, File), String> {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    for attempt in 0u32..32 {
        let candidate = folder.join(format!(".xlr8-tmp-{pid}-{nanos}-{attempt}"));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(format!("Cannot create temporary file: {err}")),
        }
    }
    Err("Cannot allocate temporary file for atomic save".to_owned())
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_copies_folders_without_overwriting() {
        let base = std::env::temp_dir().join(format!("xlr8-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let source = base.join("outside").join("assets");
        let dest = base.join("project");
        fs::create_dir_all(source.join("nested")).unwrap();
        fs::write(source.join("nested").join("a.txt"), "a").unwrap();
        fs::create_dir_all(&dest).unwrap();

        let first = import(&source, &dest).unwrap();
        assert_eq!(first.path, dest.join("assets"));
        assert!(dest.join("assets").join("nested").join("a.txt").is_file());
        let second = import(&source, &dest).unwrap();
        assert_eq!(second.path, dest.join("assets copy"));
        assert!(source.join("nested").join("a.txt").is_file());
        assert!(import(&source, &source.join("nested")).is_err());
        let _ = fs::remove_dir_all(&base);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("xlr8-ops-{tag}-{}-{nanos}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn a_folder_with_links_survives_a_move_by_copy() {
        let base = temp_dir("move-copy");
        let (plain, linked) = (base.join("plain"), base.join("linked"));
        fs::create_dir_all(plain.join("in")).unwrap();
        fs::create_dir_all(&linked).unwrap();
        fs::write(plain.join("in").join("a.txt"), "a").unwrap();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&plain, linked.join("link")).is_ok();
        // Unlike a symbolic link, a junction needs no privilege.
        #[cfg(windows)]
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .args([linked.join("link"), plain.clone()])
            .output()
            .is_ok_and(|out| out.status.success());
        assert!(made);
        assert!(move_dir_by_copy(&linked, &base.join("linked 2")).is_err());
        assert!(linked.join("link").symlink_metadata().is_ok());

        move_dir_by_copy(&plain, &base.join("plain 2")).unwrap();
        assert!(!plain.exists());
        assert!(base.join("plain 2").join("in").join("a.txt").is_file());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn saving_through_a_link_keeps_the_link() {
        let base = temp_dir("link-save");
        let shared = base.join("shared");
        fs::create_dir_all(&shared).unwrap();
        let file = shared.join("a.txt");
        fs::write(&file, "old").unwrap();
        let link = base.join("a.txt");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&file, &link);
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&file, &link);
        // Windows only lets some accounts create links.
        if linked.is_ok() {
            write_file_atomic(&link, b"new").unwrap();
            assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
            assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        }
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn validate_inputs_reject_traversal_and_empty() {
        assert_eq!(
            validate_relative_path("a/b/main.rs").unwrap(),
            PathBuf::from("a").join("b").join("main.rs")
        );
        assert!(validate_relative_path("").is_err());
        assert!(validate_relative_path("   ").is_err());
        assert!(validate_relative_path("../escape.rs").is_err());
        assert!(validate_relative_path("a/./b").is_err());
        assert!(validate_relative_path("a//b").is_err());
        assert!(validate_single_name("foo.rs").is_ok());
        assert!(validate_single_name("a/b.rs").is_err());
        assert!(validate_single_name("..").is_err());
    }

    #[test]
    fn create_file_and_dir_support_nested_paths_and_reject_collisions() {
        let root = temp_dir("create");
        let nested_file = root.join("src").join("nested").join("mod.rs");
        let out = create_file(&nested_file).expect("create nested file");
        assert_eq!(out.path, nested_file);
        assert!(!out.is_dir);
        assert!(nested_file.is_file());
        // Collision is rejected.
        assert!(create_file(&nested_file).is_err());

        let nested_dir = root.join("assets").join("icons").join("dark");
        let out = create_dir(&nested_dir).expect("create nested dir");
        assert_eq!(out.path, nested_dir);
        assert!(out.is_dir);
        assert!(nested_dir.is_dir());
        assert!(create_dir(&nested_dir).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_handles_files_dirs_case_only_and_collisions() {
        let root = temp_dir("rename");
        let a = root.join("alpha.txt");
        let b = root.join("beta.txt");
        fs::write(&a, "hello").unwrap();
        fs::write(&b, "world").unwrap();

        // Collision with existing file is rejected.
        assert!(rename(&a, &b).is_err());

        let c = root.join("gamma.txt");
        let out = rename(&a, &c).expect("rename file");
        assert_eq!(out.path, c);
        assert_eq!(out.from.as_deref(), Some(a.as_path()));
        assert!(!a.exists());
        assert_eq!(fs::read_to_string(&c).unwrap(), "hello");

        // Case-only rename in the same folder works on all platforms.
        let upper = root.join("GAMMA.TXT");
        let out = rename(&c, &upper).expect("case-only rename");
        assert_eq!(out.path, upper);
        assert_eq!(fs::read_to_string(&upper).unwrap(), "hello");

        // Moving a folder into itself via rename is blocked.
        let dir = root.join("folder");
        fs::create_dir_all(dir.join("child")).unwrap();
        assert!(rename(&dir, &dir.join("child").join("folder")).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn duplicate_numbers_copies_for_files_dotfiles_and_folders() {
        let root = temp_dir("dup");
        let f = root.join("app.rs");
        fs::write(&f, "fn main() {}").unwrap();
        let c1 = duplicate(&f).expect("copy 1");
        assert_eq!(c1.path, root.join("app copy.rs"));
        assert_eq!(fs::read_to_string(&c1.path).unwrap(), "fn main() {}");
        let c2 = duplicate(&f).expect("copy 2");
        assert_eq!(c2.path, root.join("app copy 2.rs"));

        let dot = root.join(".env");
        fs::write(&dot, "K=V").unwrap();
        let dc = duplicate(&dot).expect("dot copy");
        assert_eq!(dc.path, root.join(".env copy"));

        let dir = root.join("pkg");
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("sub").join("x.txt"), "42").unwrap();
        let dcopy = duplicate(&dir).expect("dir copy");
        assert!(dcopy.is_dir);
        assert_eq!(dcopy.path, root.join("pkg copy"));
        assert_eq!(
            fs::read_to_string(dcopy.path.join("sub").join("x.txt")).unwrap(),
            "42"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn move_path_moves_and_blocks_cycles_and_collisions() {
        let root = temp_dir("move");
        let dir_a = root.join("a");
        let dir_b = root.join("b");
        let child = dir_a.join("child");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        let file = dir_a.join("note.md");
        fs::write(&file, "# hi").unwrap();

        // Moving into same parent is rejected cleanly.
        assert!(move_path(&file, &dir_a).is_err());
        // Moving folder into itself or descendant is blocked.
        assert!(move_path(&dir_a, &dir_a).is_err());
        assert!(move_path(&dir_a, &child).is_err());

        // Move file to dir_b succeeds.
        let moved = move_path(&file, &dir_b).expect("move file");
        assert_eq!(moved.path, dir_b.join("note.md"));
        assert_eq!(moved.from.as_deref(), Some(file.as_path()));
        assert!(!file.exists());
        assert_eq!(fs::read_to_string(&moved.path).unwrap(), "# hi");

        // Collision in destination is rejected without overwriting.
        fs::write(&file, "# new").unwrap();
        assert!(move_path(&file, &dir_b).is_err());
        assert_eq!(fs::read_to_string(dir_b.join("note.md")).unwrap(), "# hi");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn permanent_delete_removes_file_and_folder_and_blocks_root() {
        let root = temp_dir("delete");
        let file = root.join("bye.txt");
        fs::write(&file, "x").unwrap();
        let out = delete(&file, false).expect("delete file");
        assert!(!out.is_dir);
        assert!(!file.exists());

        let folder = root.join("sub");
        fs::create_dir_all(folder.join("inner")).unwrap();
        fs::write(folder.join("inner").join("a.txt"), "y").unwrap();
        let out = delete(&folder, false).expect("delete folder");
        assert!(out.is_dir);
        assert!(!folder.exists());

        // Root path is always rejected.
        let fs_root = root.ancestors().last().unwrap();
        assert!(delete(fs_root, false).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn write_file_atomic_creates_overwrites_and_leaves_no_temp_files() {
        let root = temp_dir("atomic-save");
        let file = root.join("nested").join("code.rs");
        let mtime1 = write_file_atomic(&file, b"\xEF\xBB\xBFfn a() {}\r\n").expect("create");
        assert!(mtime1.is_some());
        assert_eq!(fs::read(&file).unwrap(), b"\xEF\xBB\xBFfn a() {}\r\n");

        let mtime2 = write_file_atomic(&file, b"fn b() {}\r\n").expect("overwrite");
        assert!(mtime2.is_some());
        assert_eq!(fs::read(&file).unwrap(), b"fn b() {}\r\n");

        let remaining: Vec<_> = fs::read_dir(root.join("nested"))
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(remaining, vec!["code.rs"]);

        let _ = fs::remove_dir_all(&root);
    }
}
