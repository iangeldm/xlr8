//! `lint-worker`: background thread for local syntax validation, external CLI
//! linters, and stdin/stdout document formatting (SPEC 19).
//!
//! Guarantees:
//! - Never blocks the UI thread.
//! - Zero CPU in idle (blocks on `mpsc::Receiver::recv()`).
//! - Local validation runs immediately without waiting on slow CLI linters.
//! - Saving again or closing a document immediately cancels any in-flight CLI
//!   linter or formatter for that document and kills its process tree.
//! - Hard timeouts: 30 s for CLI linters, 15 s for formatters.
//! - `CREATE_NO_WINDOW` on Windows so no console window flashes.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use winit::event_loop::EventLoopProxy;

use crate::event::UserEvent;
use crate::extensions::{ExtensionId, threads};
use crate::lint::cli::{detect_linter, parse_output};
use crate::lint::format::{detect_formatter, suggested_formatter_hint};
use crate::lint::local::validate_local;
use crate::lint::{CustomFormatterConfig, CustomLinterConfig, DocId};

/// Hard timeout for external CLI linters (30 s).
const CLI_TIMEOUT: Duration = Duration::from_secs(30);
/// Hard timeout for stdin/stdout document formatters (15 s).
const FORMAT_TIMEOUT: Duration = Duration::from_secs(15);
/// Poll interval while waiting on a running subprocess to check cancellation / timeout.
const WAIT_POLL: Duration = Duration::from_millis(25);
/// Cap captured stdout/stderr bytes so a runaway tool cannot exhaust RAM.
const MAX_CAPTURE_BYTES: usize = 8 * 1024 * 1024;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Requests sent from the UI thread to `lint-worker`.
pub enum LintRequest {
    ValidateLocal {
        doc: DocId,
        version: u64,
        path: PathBuf,
        text: Arc<str>,
    },
    RunCli {
        request: u64,
        doc: DocId,
        path: PathBuf,
        project_root: Option<PathBuf>,
        overrides: BTreeMap<String, CustomLinterConfig>,
        suppress_tsc: bool,
        suppress_cargo: bool,
    },
    Format {
        request: u64,
        doc: DocId,
        version: u64,
        path: PathBuf,
        project_root: Option<PathBuf>,
        text: String,
        overrides: BTreeMap<String, CustomFormatterConfig>,
    },
    CancelDoc {
        doc: DocId,
    },
    /// Foldable ranges of the buffer (SPEC 22).
    Folds {
        doc: DocId,
        version: u64,
        path: PathBuf,
        text: Arc<str>,
        tab_size: u8,
    },
    /// The CSS variables of the buffer (SPEC 40).
    CssVariables {
        doc: DocId,
        version: u64,
        text: Arc<str>,
    },
}

/// Handle of the `lint-worker` thread. Dropping it closes the channel and
/// cancels any in-flight subprocesses.
pub struct LintWorker {
    /// Each request with what cancels it.
    tx: mpsc::Sender<(LintRequest, Arc<AtomicBool>)>,
    active_cli: Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>>,
    active_format: Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>>,
}

impl LintWorker {
    /// Spawns `lint-worker`, delivering results through `proxy`.
    pub fn spawn(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self::spawn_with(move |ev| {
            let _ = proxy.send_event(ev);
        })
    }

    /// Spawns `lint-worker` with a custom event sink (used by unit tests).
    pub fn spawn_with<F>(emit: F) -> Self
    where
        F: Fn(UserEvent) + Send + Sync + 'static,
    {
        let (tx, rx) = mpsc::channel();
        let active_cli: Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let active_format: Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>> =
            Arc::new(Mutex::new(HashMap::new()));

        let cli_map = Arc::clone(&active_cli);
        let fmt_map = Arc::clone(&active_format);
        let emit = Arc::new(emit);

        // It also checks the syntax and the folds, with the extension off.
        let _ = threads::spawn_plain("lint-worker", move || {
            worker_loop(rx, cli_map, fmt_map, emit);
        });

        Self {
            tx,
            active_cli,
            active_format,
        }
    }

    /// Enqueues a request without blocking. Immediately flags any superseded
    /// in-flight CLI linter or formatter for cancellation.
    pub fn send(&self, req: LintRequest) {
        let cancel = match &req {
            LintRequest::RunCli { doc, .. } => register_cancel_flag(&self.active_cli, *doc),
            LintRequest::Format { doc, .. } => register_cancel_flag(&self.active_format, *doc),
            LintRequest::CancelDoc { doc } => {
                cancel_entry(&self.active_cli, *doc);
                cancel_entry(&self.active_format, *doc);
                Arc::default()
            }
            LintRequest::ValidateLocal { .. }
            | LintRequest::Folds { .. }
            | LintRequest::CssVariables { .. } => Arc::default(),
        };
        let _ = self.tx.send((req, cancel));
    }

    /// Cancels every linter and formatter, also the ones that wait.
    pub fn cancel_all(&self) {
        if let Ok(mut map) = self.active_cli.lock() {
            for flag in map.values() {
                flag.store(true, Ordering::Relaxed);
            }
            map.clear();
        }
        if let Ok(mut map) = self.active_format.lock() {
            for flag in map.values() {
                flag.store(true, Ordering::Relaxed);
            }
            map.clear();
        }
    }
}

impl Drop for LintWorker {
    fn drop(&mut self) {
        self.cancel_all();
    }
}

fn cancel_entry(map: &Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>>, doc: DocId) {
    if let Ok(mut guard) = map.lock()
        && let Some(prev) = guard.remove(&doc)
    {
        prev.store(true, Ordering::Relaxed);
    }
}

fn register_cancel_flag(
    map: &Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>>,
    doc: DocId,
) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut guard) = map.lock()
        && let Some(prev) = guard.insert(doc, Arc::clone(&flag))
    {
        prev.store(true, Ordering::Relaxed);
    }
    flag
}

fn clear_if_same(
    map: &Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>>,
    doc: DocId,
    flag: &Arc<AtomicBool>,
) {
    if let Ok(mut guard) = map.lock()
        && guard.get(&doc).is_some_and(|cur| Arc::ptr_eq(cur, flag))
    {
        guard.remove(&doc);
    }
}

fn worker_loop(
    rx: mpsc::Receiver<(LintRequest, Arc<AtomicBool>)>,
    active_cli: Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>>,
    active_format: Arc<Mutex<HashMap<DocId, Arc<AtomicBool>>>>,
    emit: Arc<dyn Fn(UserEvent) + Send + Sync>,
) {
    while let Ok((req, cancel)) = rx.recv() {
        match req {
            LintRequest::Folds {
                doc,
                version,
                path,
                text,
                tab_size,
            } => {
                let ranges = crate::files::fold::compute(&path, &text, tab_size);
                emit(UserEvent::FoldRangesReady {
                    doc,
                    version,
                    ranges: ranges.into(),
                });
            }
            LintRequest::CssVariables { doc, version, text } => {
                let variables = crate::files::colors::CssVariables::read(text.lines());
                emit(UserEvent::CssVariablesReady {
                    doc,
                    version,
                    variables: Arc::new(variables),
                });
            }
            LintRequest::ValidateLocal {
                doc,
                version,
                path,
                text,
            } => {
                let diagnostics = validate_local(&path, &text);
                emit(UserEvent::LocalDiagnosticsReady {
                    doc,
                    version,
                    diagnostics,
                });
            }
            LintRequest::RunCli {
                request,
                doc,
                path,
                project_root,
                overrides,
                suppress_tsc,
                suppress_cargo,
            } => {
                let map = Arc::clone(&active_cli);
                let emit = Arc::clone(&emit);
                let _ = threads::spawn(ExtensionId::Linters, "lint-cli", move || {
                    run_cli_job(
                        request,
                        doc,
                        &path,
                        project_root.as_deref(),
                        &overrides,
                        suppress_tsc,
                        suppress_cargo,
                        &cancel,
                        &emit,
                    );
                    clear_if_same(&map, doc, &cancel);
                });
            }
            LintRequest::Format {
                request,
                doc,
                version,
                path,
                project_root,
                text,
                overrides,
            } => {
                let map = Arc::clone(&active_format);
                let emit = Arc::clone(&emit);
                let _ = threads::spawn(ExtensionId::Linters, "lint-fmt", move || {
                    run_format_job(
                        request,
                        doc,
                        version,
                        &path,
                        project_root.as_deref(),
                        text,
                        &overrides,
                        &cancel,
                        &emit,
                    );
                    clear_if_same(&map, doc, &cancel);
                });
            }
            // Done when it was sent.
            LintRequest::CancelDoc { .. } => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_cli_job(
    request: u64,
    doc: DocId,
    path: &Path,
    project_root: Option<&Path>,
    overrides: &BTreeMap<String, CustomLinterConfig>,
    suppress_tsc: bool,
    suppress_cargo: bool,
    cancel: &AtomicBool,
    emit: &Arc<dyn Fn(UserEvent) + Send + Sync>,
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }

    let Some(resolved) = detect_linter(path, project_root, overrides) else {
        emit(UserEvent::CliDiagnosticsReady {
            request,
            doc,
            tool: None,
            diagnostics: Vec::new(),
            error: None,
        });
        return;
    };

    if crate::lsp::diagnostics::should_suppress_cli_tool(
        &resolved.tool,
        suppress_tsc,
        suppress_cargo,
    ) {
        emit(UserEvent::CliDiagnosticsReady {
            request,
            doc,
            tool: None,
            diagnostics: Vec::new(),
            error: None,
        });
        return;
    }

    let output = run_subprocess(
        &resolved.program,
        &resolved.args,
        &resolved.cwd,
        None,
        CLI_TIMEOUT,
        cancel,
    );

    if cancel.load(Ordering::Relaxed) {
        return;
    }

    match output {
        Ok(res) => {
            let file_text = std::fs::read_to_string(path).ok();
            let diagnostics = parse_output(
                resolved.format,
                &resolved.tool,
                &res.stdout,
                &res.stderr,
                path,
                &resolved.cwd,
                file_text.as_deref(),
                resolved.pattern.as_deref(),
            );
            emit(UserEvent::CliDiagnosticsReady {
                request,
                doc,
                tool: Some(resolved.tool),
                diagnostics,
                error: None,
            });
        }
        Err(RunError::Cancelled) => {}
        Err(RunError::TimedOut) => {
            emit(UserEvent::CliDiagnosticsReady {
                request,
                doc,
                tool: Some(resolved.tool.clone()),
                diagnostics: Vec::new(),
                error: Some(format!("{} timed out after 30 s", resolved.tool)),
            });
        }
        Err(RunError::Spawn(msg)) => {
            emit(UserEvent::CliDiagnosticsReady {
                request,
                doc,
                tool: Some(resolved.tool),
                diagnostics: Vec::new(),
                error: Some(msg),
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_format_job(
    request: u64,
    doc: DocId,
    version: u64,
    path: &Path,
    project_root: Option<&Path>,
    text: String,
    overrides: &BTreeMap<String, CustomFormatterConfig>,
    cancel: &AtomicBool,
    emit: &Arc<dyn Fn(UserEvent) + Send + Sync>,
) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }

    let Some(resolved) = detect_formatter(path, project_root, overrides) else {
        emit(UserEvent::DocumentFormatted {
            request,
            doc,
            version,
            tool: String::new(),
            result: Err(suggested_formatter_hint(path).to_string()),
        });
        return;
    };

    let output = run_subprocess(
        &resolved.program,
        &resolved.args,
        &resolved.cwd,
        Some(text.into_bytes()),
        FORMAT_TIMEOUT,
        cancel,
    );

    if cancel.load(Ordering::Relaxed) {
        return;
    }

    let result = match output {
        Ok(res) if res.success => Ok(res.stdout),
        Ok(res) => {
            let detail = res
                .stderr
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("formatter exited with an error")
                .trim()
                .to_string();
            Err(format!("{}: {detail}", resolved.tool))
        }
        Err(RunError::Cancelled) => return,
        Err(RunError::TimedOut) => Err(format!("{} timed out after 15 s", resolved.tool)),
        Err(RunError::Spawn(msg)) => Err(format!("{}: {msg}", resolved.tool)),
    };

    emit(UserEvent::DocumentFormatted {
        request,
        doc,
        version,
        tool: resolved.tool,
        result,
    });
}

// ---------------------------------------------------------------------------
// Subprocess runner with timeout, cancellation, and no-console flag
// ---------------------------------------------------------------------------

struct SubprocessOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

enum RunError {
    Cancelled,
    TimedOut,
    Spawn(String),
}

fn run_subprocess(
    program: &Path,
    args: &[String],
    cwd: &Path,
    stdin_bytes: Option<Vec<u8>>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<SubprocessOutput, RunError> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| RunError::Spawn(e.to_string()))?;
    let _held = threads::hold_process(ExtensionId::Linters, child.id());

    // Drain stdout and stderr concurrently so the child can never deadlock on a full pipe.
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let pipes = threads::spawn(ExtensionId::Linters, "lint-out", move || {
        read_capped(stdout_pipe)
    })
    .and_then(|stdout| {
        let stderr = threads::spawn(ExtensionId::Linters, "lint-err", move || {
            read_capped(stderr_pipe)
        })?;
        Ok((stdout, stderr))
    });
    let (stdout_handle, stderr_handle) = match pipes {
        Ok(handles) => handles,
        Err(err) => {
            kill_process_tree(&mut child);
            return Err(RunError::Spawn(err.to_string()));
        }
    };

    // Write stdin on a dedicated thread and close it immediately so formatters see EOF.
    let stdin_handle = if let (Some(bytes), Some(mut pipe)) = (stdin_bytes, child.stdin.take()) {
        let writer = threads::spawn(ExtensionId::Linters, "lint-in", move || {
            let _ = pipe.write_all(&bytes);
            drop(pipe);
        });
        match writer {
            Ok(handle) => Some(handle),
            Err(err) => {
                kill_process_tree(&mut child);
                return Err(RunError::Spawn(err.to_string()));
            }
        }
    } else {
        None
    };

    let start = Instant::now();
    let exit_status = loop {
        if cancel.load(Ordering::Relaxed) {
            kill_process_tree(&mut child);
            let _ = stdout_handle.join();
            let _ = stderr_handle.join();
            if let Some(h) = stdin_handle {
                let _ = h.join();
            }
            return Err(RunError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_process_tree(&mut child);
                    let _ = stdout_handle.join();
                    let _ = stderr_handle.join();
                    if let Some(h) = stdin_handle {
                        let _ = h.join();
                    }
                    return Err(RunError::TimedOut);
                }
                thread::sleep(WAIT_POLL);
            }
            Err(e) => {
                kill_process_tree(&mut child);
                return Err(RunError::Spawn(e.to_string()));
            }
        }
    };

    if let Some(h) = stdin_handle {
        let _ = h.join();
    }
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();

    Ok(SubprocessOutput {
        success: exit_status.success(),
        stdout,
        stderr,
    })
}

fn read_capped<R: Read>(pipe: Option<R>) -> String {
    let Some(mut reader) = pipe else {
        return String::new();
    };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let remaining = MAX_CAPTURE_BYTES.saturating_sub(buf.len());
                if remaining > 0 {
                    buf.extend_from_slice(&chunk[..n.min(remaining)]);
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn kill_process_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid = child.id().to_string();
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_validates_local_json_and_emits_event() {
        let (tx, rx) = mpsc::channel();
        let worker = LintWorker::spawn_with(move |ev| {
            let _ = tx.send(ev);
        });

        worker.send(LintRequest::ValidateLocal {
            doc: 42,
            version: 7,
            path: PathBuf::from("broken.json"),
            text: Arc::from("{\n  \"a\": \n}"),
        });

        let ev = rx.recv_timeout(Duration::from_secs(5)).expect("event");
        match ev {
            UserEvent::LocalDiagnosticsReady {
                doc,
                version,
                diagnostics,
            } => {
                assert_eq!(doc, 42);
                assert_eq!(version, 7);
                assert_eq!(diagnostics.len(), 1);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[test]
    fn subprocess_timeout_kills_hung_command() {
        let cancel = AtomicBool::new(false);
        #[cfg(windows)]
        let (prog, args) = (
            PathBuf::from("cmd.exe"),
            vec!["/C".to_string(), "ping -n 6 127.0.0.1 >NUL".to_string()],
        );
        #[cfg(not(windows))]
        let (prog, args) = (PathBuf::from("sleep"), vec!["5".to_string()]);

        let cwd = std::env::temp_dir();
        let res = run_subprocess(
            &prog,
            &args,
            &cwd,
            None,
            Duration::from_millis(150),
            &cancel,
        );
        assert!(matches!(res, Err(RunError::TimedOut)));
    }
}
