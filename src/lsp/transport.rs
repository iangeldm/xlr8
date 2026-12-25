//! JSON-RPC 2.0 `Content-Length` stdio transport with dedicated reader/writer
//! threads and guaranteed OS process-tree cleanup (SPEC 26).

use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;

use serde_json::{Value, json};

use super::protocol::{IncomingMessage, JsonRpcNotification, JsonRpcRequest};
use crate::extensions::{ExtensionId, threads};

/// Shrink the reusable reader buffer back down after a single unusually large
/// message so memory does not remain fragmented.
const READER_BUF_SHRINK_THRESHOLD: usize = 2 * 1024 * 1024;
/// Hard safety cap on a single incoming LSP message (32 MiB).
const MAX_MESSAGE_BYTES: usize = 32 * 1024 * 1024;

/// Writes a single JSON-RPC payload with `Content-Length` header.
pub fn write_framed_message<W: Write>(writer: &mut W, payload: &[u8]) -> io::Result<()> {
    write!(writer, "Content-Length: {}\r\n\r\n", payload.len())?;
    writer.write_all(payload)?;
    writer.flush()
}

/// Reads a single `Content-Length`-framed JSON-RPC message into `buf`, reusing
/// its allocation across messages. Returns `Ok(false)` on clean EOF.
pub fn read_framed_message<R: BufRead>(reader: &mut R, buf: &mut Vec<u8>) -> io::Result<bool> {
    let mut header_line = String::new();
    let mut content_length: Option<usize> = None;

    loop {
        header_line.clear();
        let n = reader.read_line(&mut header_line)?;
        if n == 0 {
            return Ok(false);
        }
        let trimmed = header_line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            if content_length.is_some() {
                break;
            }
            continue;
        }
        if let Some((name, value)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
            && let Ok(len) = value.trim().parse::<usize>()
        {
            content_length = Some(len);
        }
    }

    let len = content_length.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "missing Content-Length header in LSP frame",
        )
    })?;
    if len > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("LSP frame exceeds {MAX_MESSAGE_BYTES} byte limit ({len})"),
        ));
    }

    buf.clear();
    buf.resize(len, 0);
    reader.read_exact(buf)?;
    Ok(true)
}

/// Outbound message queued to the writer thread.
pub enum OutboundFrame {
    Payload(Vec<u8>),
    Shutdown,
}

/// Inbound event produced by the reader thread.
#[derive(Debug)]
pub enum TransportEvent {
    Message(Box<IncomingMessage>),
    Closed(Option<String>),
}

/// Platform handle guaranteeing the entire child process tree (e.g. `node.exe`
/// launched via `.cmd` on Windows) terminates when dropped.
struct ProcessGuard {
    child: Child,
    _held: threads::Held,
    #[cfg(windows)]
    job: Option<WindowsJob>,
}

impl ProcessGuard {
    fn spawn(command: &str, args: &[String], cwd: &Path) -> io::Result<Self> {
        let mut cmd = build_command(command, args, cwd);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // Start in its own process group so `killpg` cleans up the entire tree.
            unsafe {
                cmd.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
        }

        let child = cmd.spawn()?;

        #[cfg(windows)]
        let job = WindowsJob::assign_child(&child);

        Ok(Self {
            _held: threads::hold_process(ExtensionId::LanguageServers, child.id()),
            child,
            #[cfg(windows)]
            job,
        })
    }

    fn kill_tree(&mut self) {
        #[cfg(unix)]
        {
            let pid = self.child.id() as libc::pid_t;
            if pid > 0 {
                unsafe {
                    libc::killpg(pid, libc::SIGKILL);
                }
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        #[cfg(windows)]
        {
            // Dropping the Job Object with KILL_ON_JOB_CLOSE terminates any surviving children.
            self.job = None;
        }
    }
}

impl Drop for ProcessGuard {
    fn drop(&mut self) {
        self.kill_tree();
    }
}

/// On Windows, `.cmd`/`.bat` shims (like `typescript-language-server.cmd` or
/// `astro-ls.cmd`) must be launched via `cmd /C` with `CREATE_NO_WINDOW`.
fn build_command(command: &str, args: &[String], cwd: &Path) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let lower = command.to_ascii_lowercase();
        let mut cmd = if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            let mut c = Command::new("cmd.exe");
            c.arg("/C").arg(command);
            c
        } else {
            Command::new(command)
        };
        cmd.args(args)
            .current_dir(cwd)
            .creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new(command);
        cmd.args(args).current_dir(cwd);
        cmd
    }
}

#[cfg(windows)]
struct WindowsJob {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for WindowsJob {}

#[cfg(windows)]
impl WindowsJob {
    fn assign_child(child: &Child) -> Option<Self> {
        use std::mem::{size_of, zeroed};
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        };

        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job == 0 {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const info).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                CloseHandle(job);
                return None;
            }
            let proc_handle = child.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE;
            if AssignProcessToJobObject(job, proc_handle) == 0 {
                // Process may already belong to an incompatible job; fall back gracefully.
                CloseHandle(job);
                return None;
            }
            Some(Self { handle: job })
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsJob {
    fn drop(&mut self) {
        if self.handle != 0 {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

/// Live stdio JSON-RPC connection to a spawned language server process.
pub struct LspTransport {
    tx: Sender<OutboundFrame>,
    /// `None` in the tests: there is no process behind it.
    guard: Option<ProcessGuard>,
    writer_thread: Option<JoinHandle<()>>,
    reader_thread: Option<JoinHandle<()>>,
}

impl LspTransport {
    /// Spawns `command` with `args` in `cwd` and attaches reader/writer threads.
    /// Incoming messages are forwarded to `on_event`.
    pub fn spawn<F>(
        label: &str,
        command: &str,
        args: &[String],
        cwd: &Path,
        on_event: F,
    ) -> io::Result<Self>
    where
        F: Fn(TransportEvent) + Send + 'static,
    {
        let mut guard = ProcessGuard::spawn(command, args, cwd)?;
        let stdin = guard
            .child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("LSP child stdin unavailable"))?;
        let stdout = guard
            .child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("LSP child stdout unavailable"))?;

        let (tx, rx): (Sender<OutboundFrame>, Receiver<OutboundFrame>) = mpsc::channel();

        let writer_thread = threads::spawn(
            ExtensionId::LanguageServers,
            format!("lsp-w-{label}"),
            move || {
                let mut writer = BufWriter::new(stdin);
                while let Ok(frame) = rx.recv() {
                    match frame {
                        OutboundFrame::Payload(bytes) => {
                            if write_framed_message(&mut writer, &bytes).is_err() {
                                break;
                            }
                        }
                        OutboundFrame::Shutdown => break,
                    }
                }
            },
        )?;

        let reader_thread = threads::spawn(
            ExtensionId::LanguageServers,
            format!("lsp-r-{label}"),
            move || {
                let mut reader = BufReader::with_capacity(64 * 1024, stdout);
                let mut buf = Vec::with_capacity(16 * 1024);
                loop {
                    match read_framed_message(&mut reader, &mut buf) {
                        Ok(true) => {
                            if let Ok(msg) = serde_json::from_slice::<IncomingMessage>(&buf) {
                                on_event(TransportEvent::Message(Box::new(msg)));
                            }
                            if buf.capacity() > READER_BUF_SHRINK_THRESHOLD {
                                buf = Vec::with_capacity(16 * 1024);
                            }
                        }
                        Ok(false) => {
                            on_event(TransportEvent::Closed(None));
                            break;
                        }
                        Err(err) => {
                            on_event(TransportEvent::Closed(Some(err.to_string())));
                            break;
                        }
                    }
                }
            },
        )?;

        Ok(Self {
            tx,
            guard: Some(guard),
            writer_thread: Some(writer_thread),
            reader_thread: Some(reader_thread),
        })
    }

    /// A connection whose outgoing messages arrive at the receiver.
    #[cfg(test)]
    pub fn fake() -> (Self, Receiver<OutboundFrame>) {
        let (tx, rx) = mpsc::channel();
        let transport = Self {
            tx,
            guard: None,
            writer_thread: None,
            reader_thread: None,
        };
        (transport, rx)
    }

    /// Sends a JSON-RPC request (`id`, `method`, `params`).
    pub fn send_request(&self, id: u64, method: &str, params: Option<Value>) -> bool {
        let req = JsonRpcRequest::new(id, method, params);
        let Ok(bytes) = serde_json::to_vec(&req) else {
            return false;
        };
        self.tx.send(OutboundFrame::Payload(bytes)).is_ok()
    }

    /// Sends a JSON-RPC notification (`method`, `params`).
    pub fn send_notification(&self, method: &str, params: Option<Value>) -> bool {
        let notif = JsonRpcNotification::new(method, params);
        let Ok(bytes) = serde_json::to_vec(&notif) else {
            return false;
        };
        self.tx.send(OutboundFrame::Payload(bytes)).is_ok()
    }

    /// Sends a JSON-RPC response (`id`, `result`) to a server-initiated request
    /// such as `workspace/configuration` or `client/registerCapability`.
    pub fn send_response(&self, id: Value, result: Value) -> bool {
        let resp = json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        });
        let Ok(bytes) = serde_json::to_vec(&resp) else {
            return false;
        };
        self.tx.send(OutboundFrame::Payload(bytes)).is_ok()
    }

    /// Cancels an in-flight request via `$/cancelRequest`.
    pub fn cancel_request(&self, id: u64) -> bool {
        self.send_notification("$/cancelRequest", Some(json!({ "id": id })))
    }

    /// Sends `shutdown` + `exit` and tears down the child process tree cleanly.
    pub fn shutdown(mut self, shutdown_id: u64) {
        let _ = self.send_request(shutdown_id, "shutdown", None);
        let _ = self.send_notification("exit", None);
        let _ = self.tx.send(OutboundFrame::Shutdown);
        if let Some(h) = self.writer_thread.take() {
            let _ = h.join();
        }
        if let Some(guard) = &mut self.guard {
            guard.kill_tree();
        }
        if let Some(h) = self.reader_thread.take() {
            let _ = h.join();
        }
    }
}

impl Drop for LspTransport {
    fn drop(&mut self) {
        let _ = self.tx.send(OutboundFrame::Shutdown);
        if let Some(guard) = &mut self.guard {
            guard.kill_tree();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn framing_round_trips_multiple_messages_and_handles_eof() {
        let mut wire = Vec::new();
        let m1 = serde_json::to_vec(&JsonRpcRequest::new(1, "initialize", Some(json!({}))))
            .expect("json");
        let m2 = serde_json::to_vec(&JsonRpcNotification::new("initialized", Some(json!({}))))
            .expect("json");
        let m3 = serde_json::to_vec(&JsonRpcNotification::new(
            "$/cancelRequest",
            Some(json!({ "id": 1 })),
        ))
        .expect("json");

        write_framed_message(&mut wire, &m1).expect("w1");
        write_framed_message(&mut wire, &m2).expect("w2");
        write_framed_message(&mut wire, &m3).expect("w3");

        let mut reader = BufReader::new(Cursor::new(wire));
        let mut buf = Vec::new();

        assert!(read_framed_message(&mut reader, &mut buf).expect("r1"));
        let parsed1: IncomingMessage = serde_json::from_slice(&buf).expect("p1");
        assert_eq!(parsed1.method.as_deref(), Some("initialize"));

        assert!(read_framed_message(&mut reader, &mut buf).expect("r2"));
        let parsed2: IncomingMessage = serde_json::from_slice(&buf).expect("p2");
        assert_eq!(parsed2.method.as_deref(), Some("initialized"));

        assert!(read_framed_message(&mut reader, &mut buf).expect("r3"));
        let parsed3: IncomingMessage = serde_json::from_slice(&buf).expect("p3");
        assert_eq!(parsed3.method.as_deref(), Some("$/cancelRequest"));

        assert!(!read_framed_message(&mut reader, &mut buf).expect("eof"));
    }

    #[test]
    fn mock_lsp_session_roundtrip_initialize_completion_cancel_shutdown() {
        // Simulate a full client <-> mock-server JSON-RPC conversation in memory.
        let mut client_to_server = Vec::new();
        let mut server_to_client = Vec::new();

        let send = |sink: &mut Vec<u8>, val: &Value| {
            let bytes = serde_json::to_vec(val).expect("serialize");
            write_framed_message(sink, &bytes).expect("frame");
        };

        send(
            &mut client_to_server,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        );
        send(
            &mut client_to_server,
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "textDocument/completion", "params": {} }),
        );
        send(
            &mut client_to_server,
            &json!({ "jsonrpc": "2.0", "method": "$/cancelRequest", "params": { "id": 2 } }),
        );
        send(
            &mut client_to_server,
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown" }),
        );

        // Mock server processes incoming frames and writes responses.
        let mut srv_reader = BufReader::new(Cursor::new(client_to_server));
        let mut buf = Vec::new();
        let mut cancelled_ids = Vec::new();
        while read_framed_message(&mut srv_reader, &mut buf).expect("read") {
            let msg: IncomingMessage = serde_json::from_slice(&buf).expect("parse");
            match msg.method.as_deref() {
                Some("initialize") => {
                    send(
                        &mut server_to_client,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": msg.id,
                            "result": {
                                "capabilities": {
                                    "textDocumentSync": 2,
                                    "completionProvider": { "triggerCharacters": [".", "/"], "resolveProvider": true },
                                    "hoverProvider": true,
                                    "definitionProvider": true
                                }
                            }
                        }),
                    );
                }
                Some("$/cancelRequest") => {
                    if let Some(id) = msg.params.and_then(|p| p.get("id").and_then(Value::as_u64)) {
                        cancelled_ids.push(id);
                    }
                }
                Some("shutdown") => {
                    send(
                        &mut server_to_client,
                        &json!({ "jsonrpc": "2.0", "id": msg.id, "result": null }),
                    );
                }
                _ => {}
            }
        }
        assert_eq!(cancelled_ids, vec![2]);

        // Client reads initialize response and verifies parsed capabilities.
        let mut cli_reader = BufReader::new(Cursor::new(server_to_client));
        assert!(read_framed_message(&mut cli_reader, &mut buf).expect("init resp"));
        let init_msg: IncomingMessage = serde_json::from_slice(&buf).expect("parse init");
        let caps = crate::lsp::protocol::ParsedServerCapabilities::from_json(
            init_msg
                .result
                .as_ref()
                .unwrap()
                .get("capabilities")
                .unwrap(),
        );
        assert_eq!(
            caps.sync_kind,
            crate::lsp::protocol::TextDocumentSyncKind::Incremental
        );
        assert!(caps.completion_resolve);
        assert!(caps.hover_provider);
        assert!(caps.definition_provider);
    }
}
