//! The phone's Files view (SPEC 33): folders and file pieces of one root,
//! read on the `remote-files` thread. Nothing here writes.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::protocol::{DirEntry, FILE_CHUNK, FILE_LIMIT, LIST_ENTRIES};

/// `path`, relative and with `/`, inside `root`. `None` for anything that
/// could leave it: `..`, an absolute path, a drive, or a link out of it.
pub fn resolve(root: &Path, path: &str) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let mut full = root.clone();
    if !path.is_empty() {
        for part in path.split('/') {
            if matches!(part, "" | "." | "..") || part.contains(['\\', ':', '\0']) {
                return None;
            }
            full.push(part);
        }
    }
    let full = full.canonicalize().ok()?;
    full.starts_with(&root).then_some(full)
}

/// The entries of a folder, folders first, and whether some were left out.
pub fn list(dir: &Path) -> io::Result<(Vec<DirEntry>, bool)> {
    let mut entries: Vec<DirEntry> = fs::read_dir(dir)?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            if name == ".git" {
                return None;
            }
            // Follows links, to tell a folder from a file.
            let meta = fs::metadata(entry.path()).ok()?;
            (meta.is_dir() || meta.is_file()).then(|| DirEntry {
                name,
                dir: meta.is_dir(),
                size: if meta.is_dir() { 0 } else { meta.len() },
            })
        })
        .collect();
    entries.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
    let truncated = entries.len() > LIST_ENTRIES;
    entries.truncate(LIST_ENTRIES);
    Ok((entries, truncated))
}

/// Why a piece of a file cannot be sent.
#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    NotAFile,
    TooBig,
    Unreadable,
}

/// Up to [`FILE_CHUNK`] bytes from `offset`, and the file's size.
pub fn chunk(path: &Path, offset: u64) -> Result<(u64, Vec<u8>), Refused> {
    let unreadable = |_| Refused::Unreadable;
    // Before opening: a pipe would block.
    if !fs::metadata(path).map_err(unreadable)?.is_file() {
        return Err(Refused::NotAFile);
    }
    let mut file = File::open(path).map_err(unreadable)?;
    let size = file.metadata().map_err(unreadable)?.len();
    if size > FILE_LIMIT {
        return Err(Refused::TooBig);
    }
    file.seek(SeekFrom::Start(offset)).map_err(unreadable)?;
    let mut data = Vec::new();
    file.take(FILE_CHUNK as u64)
        .read_to_end(&mut data)
        .map_err(unreadable)?;
    Ok((size, data))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("xlr8-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("project/src")).unwrap();
        fs::create_dir_all(root.join("project/.git")).unwrap();
        fs::write(root.join("secret.txt"), "out").unwrap();
        fs::write(root.join("project/b.txt"), "hello").unwrap();
        fs::write(root.join("project/A.md"), "# a").unwrap();
        root
    }

    #[test]
    fn nothing_leaves_the_root() {
        let base = tree("escape");
        let root = base.join("project");
        assert!(resolve(&root, "").is_some());
        assert!(resolve(&root, "src").is_some());
        for bad in [
            "..",
            "../secret.txt",
            "src/../../secret.txt",
            "/etc",
            "C:",
            "src\\..",
            "./b.txt",
            "missing",
        ] {
            assert!(resolve(&root, bad).is_none(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&base, root.join("link")).unwrap();
            assert!(resolve(&root, "link/secret.txt").is_none());
        }
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn folders_come_first_and_git_stays_hidden() {
        let base = tree("list");
        let (entries, truncated) = list(&base.join("project")).unwrap();
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["src", "A.md", "b.txt"]);
        assert_eq!((entries[2].size, truncated), (5, false));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_file_is_sent_in_pieces() {
        let base = tree("chunks");
        let big = base.join("project/big.bin");
        let data: Vec<u8> = (0..FILE_CHUNK + 10).map(|i| i as u8).collect();
        fs::write(&big, &data).unwrap();
        let (size, first) = chunk(&big, 0).unwrap();
        let (_, rest) = chunk(&big, first.len() as u64).unwrap();
        assert_eq!(size as usize, data.len());
        assert_eq!([first, rest].concat(), data);
        assert_eq!(chunk(&base.join("project"), 0), Err(Refused::NotAFile));
        let _ = fs::remove_dir_all(base);
    }
}
