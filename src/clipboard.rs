//! System clipboard access on a dedicated thread.
//!
//! `arboard` calls can block (on X11 reading waits for the selection owner),
//! so they never run on the event loop: requests go over a channel to the
//! `clipboard` thread, which owns the `arboard::Clipboard` (created on first
//! use). If the clipboard is unavailable the thread logs a warning and the
//! request does nothing.

use std::sync::{OnceLock, mpsc};
use std::thread;

use winit::event_loop::EventLoopProxy;

use crate::event::UserEvent;

/// Pastes larger than this are written to the PTY from a short-lived
/// thread, so a full PTY cannot block the event loop.
pub const PASTE_THREAD_BYTES: usize = 64 * 1024;

/// Which clipboard a request targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardKind {
    Clipboard,
    /// X11/Wayland PRIMARY selection; only has an effect on Linux.
    Primary,
}

/// Where pasted text goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteTarget {
    Pty,
    /// The search bar query.
    SearchQuery,
    /// The built-in multiline input editor (SPEC 08).
    InputEditor,
    /// The input of a text utility (SPEC 35).
    UtilityInput,
    /// The config.json page of the settings screen (SPEC 10).
    SettingsJson,
    /// The text field being edited in the settings screen.
    SettingsField,
    /// The Source Control commit message box (SPEC 17).
    ScmMessage,
    /// The built-in code editor buffer (SPEC 18).
    CodeEditor,
    /// The viewer/editor Find or Replace field (SPEC 18).
    ViewerSearch,
    /// A field of the API client (SPEC 28).
    ApiField,
    /// The SQL client (SPEC 37): the password, the filter or an editor.
    #[cfg(feature = "sql")]
    SqlField,
    /// `paste_or_literal` (Ctrl+V): the PTY, or `^V` when the clipboard
    /// has no text (an empty [`UserEvent::Paste`]).
    PtyOrLiteral,
}

enum ClipboardRequest {
    Store(ClipboardKind, String),
    StoreImage(arboard::ImageData<'static>),
    Load(ClipboardKind, PasteTarget),
}

/// Handle to the lazily-started `clipboard` thread.
pub struct ClipboardWorker {
    proxy: EventLoopProxy<UserEvent>,
    tx: OnceLock<Option<mpsc::Sender<ClipboardRequest>>>,
}

impl ClipboardWorker {
    /// Creates a lazy handle; the `clipboard` thread spawns on the first
    /// `store` or `load` request so startup pays zero thread cost.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            proxy,
            tx: OnceLock::new(),
        }
    }

    fn sender(&self) -> Option<&mpsc::Sender<ClipboardRequest>> {
        self.tx
            .get_or_init(|| {
                let (tx, rx) = mpsc::channel();
                let proxy = self.proxy.clone();
                match thread::Builder::new()
                    .name("clipboard".into())
                    .spawn(move || run(&rx, &proxy))
                {
                    Ok(_) => Some(tx),
                    Err(err) => {
                        log::warn!("clipboard thread failed to start: {err}");
                        None
                    }
                }
            })
            .as_ref()
    }

    /// Copies `text` to `kind`.
    pub fn store(&self, kind: ClipboardKind, text: String) {
        self.send(ClipboardRequest::Store(kind, text));
    }

    /// Copies an image: RGBA with straight alpha.
    pub fn store_image(&self, width: u32, height: u32, pixels: Vec<u8>) {
        self.send(ClipboardRequest::StoreImage(arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: pixels.into(),
        }));
    }

    /// Reads `kind` and sends its text to `target` as [`UserEvent::Paste`].
    pub fn load(&self, kind: ClipboardKind, target: PasteTarget) {
        self.send(ClipboardRequest::Load(kind, target));
    }

    fn send(&self, request: ClipboardRequest) {
        if let Some(tx) = self.sender()
            && tx.send(request).is_err()
        {
            log::warn!("clipboard thread is not running; request dropped");
        }
    }
}

/// Thread body: serves requests until the app drops its handle.
fn run(rx: &mpsc::Receiver<ClipboardRequest>, proxy: &EventLoopProxy<UserEvent>) {
    let mut clipboard: Option<arboard::Clipboard> = None;
    for request in rx {
        if clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(new) => clipboard = Some(new),
                Err(err) => {
                    log::warn!("clipboard unavailable: {err}");
                    continue;
                }
            }
        }
        let Some(clipboard) = clipboard.as_mut() else {
            continue;
        };
        match request {
            ClipboardRequest::Store(kind, text) => {
                let mut result = store(clipboard, kind, text.clone());
                // Another program can hold the Windows clipboard for a few
                // milliseconds: try again before giving up.
                for _ in 0..CLIPBOARD_RETRIES {
                    if !matches!(result, Err(arboard::Error::ClipboardOccupied)) {
                        break;
                    }
                    thread::sleep(CLIPBOARD_RETRY_WAIT);
                    result = store(clipboard, kind, text.clone());
                }
                if let Err(err) = result {
                    log::warn!("copy to {kind:?} failed: {err}");
                }
            }
            ClipboardRequest::StoreImage(image) => {
                if let Err(err) = clipboard.set_image(image) {
                    log::warn!("copying an image failed: {err}");
                }
            }
            ClipboardRequest::Load(kind, target) => match load_retrying(clipboard, kind) {
                Ok(text) if !text.is_empty() => {
                    if proxy.send_event(UserEvent::Paste(target, text)).is_err() {
                        return;
                    }
                }
                // Non-text content (an image) is not an error worth a warning;
                // Ctrl+V then sends `^V` to the program.
                Ok(_) | Err(arboard::Error::ContentNotAvailable) => {
                    log::debug!("no text to paste from {kind:?}");
                    if target == PasteTarget::PtyOrLiteral
                        && proxy
                            .send_event(UserEvent::Paste(target, String::new()))
                            .is_err()
                    {
                        return;
                    }
                }
                Err(err) => log::warn!("paste from {kind:?} failed: {err}"),
            },
        }
    }
}

#[cfg(target_os = "linux")]
fn store(
    clipboard: &mut arboard::Clipboard,
    kind: ClipboardKind,
    text: String,
) -> Result<(), arboard::Error> {
    use arboard::{LinuxClipboardKind, SetExtLinux};
    let target = match kind {
        ClipboardKind::Clipboard => LinuxClipboardKind::Clipboard,
        ClipboardKind::Primary => LinuxClipboardKind::Primary,
    };
    clipboard.set().clipboard(target).text(text)
}

#[cfg(target_os = "linux")]
fn load(clipboard: &mut arboard::Clipboard, kind: ClipboardKind) -> Result<String, arboard::Error> {
    use arboard::{GetExtLinux, LinuxClipboardKind};
    let target = match kind {
        ClipboardKind::Clipboard => LinuxClipboardKind::Clipboard,
        ClipboardKind::Primary => LinuxClipboardKind::Primary,
    };
    clipboard.get().clipboard(target).text()
}

#[cfg(not(target_os = "linux"))]
fn load(clipboard: &mut arboard::Clipboard, kind: ClipboardKind) -> Result<String, arboard::Error> {
    match kind {
        ClipboardKind::Clipboard => clipboard.get_text(),
        ClipboardKind::Primary => Ok(String::new()),
    }
}

#[cfg(not(target_os = "linux"))]
fn store(
    clipboard: &mut arboard::Clipboard,
    kind: ClipboardKind,
    text: String,
) -> Result<(), arboard::Error> {
    match kind {
        ClipboardKind::Clipboard => clipboard.set_text(text),
        // There is no PRIMARY selection outside Linux.
        ClipboardKind::Primary => Ok(()),
    }
}

/// Attempts after the first when the clipboard is held by another program.
const CLIPBOARD_RETRIES: usize = 5;
const CLIPBOARD_RETRY_WAIT: std::time::Duration = std::time::Duration::from_millis(20);

/// [`load`], tried again while another program holds the clipboard.
fn load_retrying(
    clipboard: &mut arboard::Clipboard,
    kind: ClipboardKind,
) -> Result<String, arboard::Error> {
    let mut result = load(clipboard, kind);
    for _ in 0..CLIPBOARD_RETRIES {
        if !matches!(result, Err(arboard::Error::ClipboardOccupied)) {
            break;
        }
        thread::sleep(CLIPBOARD_RETRY_WAIT);
        result = load(clipboard, kind);
    }
    result
}

/// Lines in pasted `text` (`\n` or `\r\n` separated; a trailing line
/// break does not start a new line).
pub fn line_count(text: &str) -> usize {
    text.lines().count()
}

/// Bytes to write to the PTY for pasted `text`.
///
/// Line breaks (`\r\n` and `\n`) become `\r`, as typing Enter would. With
/// bracketed paste the text is wrapped in `ESC[200~` … `ESC[201~` and its
/// `ESC` and `^C` bytes are removed, so pasted text cannot end the paste
/// early and run commands.
pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
    if !bracketed {
        return normalized.into_bytes();
    }
    let mut out = Vec::with_capacity(normalized.len() + 12);
    out.extend_from_slice(b"\x1b[200~");
    out.extend(
        normalized
            .bytes()
            .filter(|&byte| byte != 0x1b && byte != 0x03),
    );
    out.extend_from_slice(b"\x1b[201~");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_lines() {
        assert_eq!(line_count(""), 0);
        assert_eq!(line_count("one"), 1);
        assert_eq!(line_count("one\n"), 1);
        assert_eq!(line_count("a\nb\nc"), 3);
        assert_eq!(line_count("a\r\nb\r\n"), 2);
    }

    #[test]
    fn line_breaks_become_carriage_returns() {
        assert_eq!(paste_bytes("a\r\nb\nc", false), b"a\rb\rc");
        assert_eq!(paste_bytes("one line", false), b"one line");
        assert_eq!(paste_bytes("a\r\n\r\n", false), b"a\r\r");
    }

    #[test]
    fn bracketed_paste_wraps_the_text() {
        assert_eq!(paste_bytes("ls\npwd", true), b"\x1b[200~ls\rpwd\x1b[201~");
    }

    #[test]
    fn bracketed_paste_filters_esc_and_ctrl_c() {
        // A paste that tries to close the bracket and run a command.
        let evil = "x\x1b[201~rm -rf ~\x03\n";
        assert_eq!(
            paste_bytes(evil, true),
            b"\x1b[200~x[201~rm -rf ~\r\x1b[201~"
        );
        // Without bracketed paste nothing is filtered (there is no bracket
        // to escape).
        assert_eq!(paste_bytes("a\x1bb", false), b"a\x1bb");
    }
}
