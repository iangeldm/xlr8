//! «Reveal in file manager» (SPEC 13): shows a file or folder selected in
//! the OS file manager, always from its own thread.
//!
//! - Windows: `explorer.exe /select,"<path>"` (no console window).
//! - macOS: `open -R <path>`.
//! - Linux: `org.freedesktop.FileManager1.ShowItems` over D-Bus with
//!   `gdbus call`; without that service (or `gdbus`), the parent folder
//!   opens with the default app.

use std::path::{Path, PathBuf};

/// Reveals `path` in a background thread; `on_error` gets a message for
/// the user when nothing could be shown.
pub fn reveal(path: PathBuf, on_error: impl FnOnce(String) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("reveal".into())
        .spawn(move || {
            if let Err(err) = reveal_now(&path) {
                log::warn!("files: cannot reveal {}: {err}", path.display());
                on_error(format!("Cannot reveal {}: {err}", display_name(&path)));
            }
        });
    if let Err(err) = spawned {
        log::warn!("files: reveal thread failed to start: {err}");
    }
}

/// Opens the folder `path` itself in the OS file manager, in a background
/// thread (the status line's folder, v0.17.0).
pub fn open_folder(path: PathBuf, on_error: impl FnOnce(String) + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("open-folder".into())
        .spawn(move || {
            if let Err(err) = open::that_detached(&path) {
                log::warn!("files: cannot open {}: {err}", path.display());
                on_error(format!("Cannot open {}: {err}", display_name(&path)));
            }
        });
    if let Err(err) = spawned {
        log::warn!("files: open-folder thread failed to start: {err}");
    }
}

fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(windows)]
fn reveal_now(path: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // explorer.exe parses `/select,` itself: the quoted path goes as one
    // raw argument. Its exit code is 1 even on success, so only a spawn
    // failure counts.
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(drop)
        .map_err(|err| err.to_string())
}

#[cfg(target_os = "macos")]
fn reveal_now(path: &Path) -> Result<(), String> {
    let status = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .status()
        .map_err(|err| err.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("`open -R` exited with {status}"))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn reveal_now(path: &Path) -> Result<(), String> {
    let uri = file_uri(path);
    let shown = std::process::Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--timeout",
            "3",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
        ])
        .arg(format!("['{uri}']"))
        .arg("")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if shown {
        return Ok(());
    }
    // No FileManager1 service: the folder that holds it.
    let parent = path.parent().unwrap_or(path);
    open::that_detached(parent).map_err(|err| err.to_string())
}

#[cfg(not(any(unix, windows)))]
fn reveal_now(path: &Path) -> Result<(), String> {
    let parent = path.parent().unwrap_or(path);
    open::that_detached(parent).map_err(|err| err.to_string())
}

/// `file://` URI of an absolute path, percent-encoding everything but
/// unreserved characters and `/`.
#[cfg_attr(not(all(unix, not(target_os = "macos"))), allow(dead_code))]
pub fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let slash = if text.starts_with('/') { "" } else { "/" };
    let path = crate::encoding::percent_encode(&text, |b| b == b'/');
    format!("file://{slash}{path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uris_are_percent_encoded() {
        assert_eq!(
            file_uri(Path::new("/home/a b/ñ'x.rs")),
            "file:///home/a%20b/%C3%B1%27x.rs"
        );
        assert_eq!(file_uri(Path::new("C:/dev/x.rs")), "file:///C%3A/dev/x.rs");
    }
}
