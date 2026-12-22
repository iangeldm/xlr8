//! Terminal session: PTY + child shell + `alacritty_terminal` emulator.
//!
//! Threads:
//! - reader: reads PTY output, feeds the VT processor, wakes the event loop.
//! - waiter: blocks on the child and reports its exit. Needed because ConPTY
//!   does not close the output pipe when the child exits.
//!
//! Neither thread touches wgpu.
//!
//! The reader also scans the output for shell integration marks (OSC 133,
//! 633;E, 7): it feeds vte up to the end of each mark through a
//! [`LineTracker`], takes the cursor's absolute line there and applies the
//! mark to the session's [`CommandLog`].
//!
//! On Windows the reader also watches for ConPTY's win32-input-mode request
//! (`CSI ?9001h` / `CSI ?9001l`), which `alacritty_terminal` does not track.

use std::error::Error;
use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Instant, SystemTime};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::ClipboardType;
use alacritty_terminal::term::{Config, Osc52, TermMode};

use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle, Processor};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::clipboard::ClipboardKind;
use crate::config::{self as settings, CursorShapeConfig};
use crate::event::{TabId, UserEvent};
use crate::input::{KeyboardMode, KittyFlags};
use crate::remote::tap::RemoteTap;
use crate::renderer::{CellMetrics, ViewportInsets};
use crate::restore::prelude::{Prelude, replay};
use crate::restore::store::{OutputSink, OutputSource};
use crate::shell::SessionNotifier;
use crate::shell::marks::{Mark, MarkScanner, local_hostname};
use crate::shell::profiles::Profile;
use crate::shell::record::{AbsLine, CommandLog};
use crate::shell::tracker::{LineCounter, LineTracker};
use crate::ssh::session::{RemoteCwd, Seen, SshLaunch, SshReader, SshSession};

/// Bytes written per writer lock by [`TermSession::write_in_background`].
const PASTE_CHUNK_BYTES: usize = 4 * 1024;

/// Size of the PTY read buffer.
const READ_BUFFER_SIZE: usize = 64 * 1024;

/// PTY writer shared between the event loop (keyboard input) and the reader
/// thread (terminal replies such as cursor position reports).
pub type SharedWriter = Arc<Mutex<Box<dyn Write + Send>>>;

/// Grid size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TermSize {
    pub cols: usize,
    pub rows: usize,
}

impl TermSize {
    /// Cells that fit in `width`×`height` physical pixels after removing
    /// `insets` (chrome bars) and `padding` px on each side, at least 1×1.
    pub fn from_pixels(
        width: u32,
        height: u32,
        cell: CellMetrics,
        padding: f32,
        insets: ViewportInsets,
    ) -> Self {
        let fit = |inner: f32, cell_px: f32| {
            if cell_px > 0.0 && inner > 0.0 {
                ((inner / cell_px).floor() as usize).max(1)
            } else {
                1
            }
        };
        Self {
            cols: fit(
                width as f32 - insets.left - insets.right - 2.0 * padding,
                cell.width,
            ),
            rows: fit(
                height as f32 - insets.top - insets.bottom - 2.0 * padding,
                cell.height,
            ),
        }
    }

    fn pty_size(self) -> PtySize {
        PtySize {
            rows: u16::try_from(self.rows).unwrap_or(u16::MAX),
            cols: u16::try_from(self.cols).unwrap_or(u16::MAX),
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

impl Dimensions for TermSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// Window title (OSC 0/2) that ends `xlr8 --bench`: the bench file prints
/// it last. ConPTY does not close the pipe when the child exits, so EOF
/// cannot mark the end.
pub const BENCH_DONE_TITLE: &str = "xlr8-bench-done";

/// A [`SessionNotifier`] with its type erased, so [`TermSession`] and
/// `Term<EventProxy>` do not become generic over it.
pub struct Notifier(Box<dyn ErasedNotifier>);

impl Notifier {
    fn new<N: SessionNotifier>(notifier: N) -> Self {
        Self(Box::new(notifier))
    }

    /// Delivers `event`; `false` if nobody is listening.
    fn notify(&self, event: UserEvent) -> bool {
        self.0.notify_erased(event)
    }
}

impl Clone for Notifier {
    fn clone(&self) -> Self {
        Self(self.0.clone_erased())
    }
}

/// Object-safe form of [`SessionNotifier`] (which is `Clone`).
trait ErasedNotifier: Send {
    fn notify_erased(&self, event: UserEvent) -> bool;
    fn clone_erased(&self) -> Box<dyn ErasedNotifier>;
}

impl<N: SessionNotifier> ErasedNotifier for N {
    fn notify_erased(&self, event: UserEvent) -> bool {
        self.notify(event)
    }

    fn clone_erased(&self) -> Box<dyn ErasedNotifier> {
        Box::new(self.clone())
    }
}

/// Receives events from `Term`: replies to terminal queries (`PtyWrite`) go
/// back to the PTY; title, bell and OSC 52 copy requests go to the event
/// loop, with the bench sentinel title as [`UserEvent::BenchDone`]. The rest
/// is ignored.
#[derive(Clone)]
pub struct EventProxy {
    tab_id: TabId,
    writer: SharedWriter,
    notifier: Notifier,
}

impl EventListener for EventProxy {
    fn send_event(&self, event: Event) {
        let user_event = match event {
            Event::PtyWrite(text) => {
                write_all(&self.writer, text.as_bytes());
                return;
            }
            // OSC 4/10/11 queries: a program picks its colors for the theme.
            Event::ColorRequest(index, format) => {
                if let Some([r, g, b]) = crate::renderer::palette::active_color(index) {
                    let reply = format(alacritty_terminal::vte::ansi::Rgb { r, g, b });
                    write_all(&self.writer, reply.as_bytes());
                }
                return;
            }
            Event::Title(title) if is_bench_done(&title) => UserEvent::BenchDone,
            Event::Title(title) => UserEvent::Title(self.tab_id, title),
            Event::ResetTitle => UserEvent::ResetTitle(self.tab_id),
            Event::Bell => UserEvent::Bell(self.tab_id),
            Event::ClipboardStore(kind, text) => {
                let kind = match kind {
                    ClipboardType::Clipboard => ClipboardKind::Clipboard,
                    ClipboardType::Selection => ClipboardKind::Primary,
                };
                UserEvent::ClipboardStore(self.tab_id, kind, text)
            }
            Event::ClipboardLoad(kind, _) => {
                log::debug!("OSC 52 clipboard read ({kind:?}) ignored");
                return;
            }
            _ => return,
        };
        if !self.notifier.notify(user_event) {
            log::debug!("event loop closed; terminal event dropped");
        }
    }
}

/// Whether a window title set by the child is the bench end sentinel.
fn is_bench_done(title: &str) -> bool {
    title == BENCH_DONE_TITLE
}

/// What a session launches.
pub struct Launch {
    pub command: CommandBuilder,
    /// Nonce that `OSC 633;E` must carry; empty in classic mode (no command
    /// text is accepted).
    pub nonce: String,
    /// The cwd the shell starts in, until the first OSC 7.
    pub cwd: Option<PathBuf>,
    /// Where the reader reports new output for the saved session (SPEC 14);
    /// `None` when this instance does not own the session.
    pub save: Option<OutputSink>,
    /// A restored tab's saved output and blocks, fed before the first PTY
    /// read (SPEC 14).
    pub prelude: Option<Prelude>,
    /// Local server URLs in the output (SPEC 14, `browser.detect_ports`).
    pub ports: Option<crate::ports::PortScanner>,
    /// An SSH profile (SPEC 36).
    pub ssh: Option<Box<SshLaunch>>,
    /// A restored SSH tab: show its saved output and launch nothing.
    pub disconnected: bool,
}

impl Launch {
    /// `command` without shell integration.
    pub fn classic(command: CommandBuilder) -> Self {
        Self {
            command,
            nonce: String::new(),
            cwd: None,
            save: None,
            prelude: None,
            ports: None,
            ssh: None,
            disconnected: false,
        }
    }
}

pub struct TermSession {
    term: Arc<FairMutex<Term<EventProxy>>>,
    /// Commands seen through shell integration marks; written only by the
    /// reader thread.
    command_log: Arc<Mutex<CommandLog>>,
    /// Shared with the reader thread so [`TermSession::resize`] can sync
    /// `lines_to_history` immediately after `Term::resize`.
    counter: Arc<Mutex<LineCounter>>,
    writer: SharedWriter,
    /// `None` once [`TermSession::close_pty`] dropped it.
    master: Option<Box<dyn MasterPty + Send>>,
    /// The shell's process id (for the foreground check on Unix).
    #[cfg_attr(not(unix), allow(dead_code))]
    shell_pid: Option<u32>,
    /// The shell exited (set by the waiter thread).
    exited: Arc<AtomicBool>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    output_pending: Arc<AtomicBool>,
    /// A `CommandLogChanged` wakeup is in flight.
    log_pending: Arc<AtomicBool>,
    /// Whether ConPTY asked for win32-input-mode (`CSI ?9001h`). Written by
    /// the reader thread; always `false` outside Windows.
    win32_input: Arc<AtomicBool>,
    /// xterm `modifyOtherKeys` level (`CSI > 4 ; N m`, 0 = off, 1 or 2 = on).
    /// Written by the reader thread (`alacritty_terminal` does not track it).
    modify_other_keys: Arc<AtomicU8>,
    size: TermSize,
    /// While the phone sized this terminal (SPEC 29): the PC's size, to go
    /// back to.
    pc_size: Option<TermSize>,
    /// Typed or pasted on this PC since the last check.
    local_input: AtomicBool,
    /// Where the reader queues output for the phone.
    remote_tap: Arc<RemoteTap>,
    /// The PTY was resized since the last [`TermSession::take_resized`].
    resized: AtomicBool,
    /// When the PTY was last resized: the console repaints its screen then
    /// (ConPTY reprints every line), which is not new output.
    resized_at: Option<Instant>,
    /// Total number of effective PTY resizes performed on this session.
    resize_count: u32,
    tab_id: TabId,
    /// Saved session (SPEC 14): told about resizes (the reflow invalidates
    /// the converted lines).
    save: Option<OutputSink>,
    /// Only in SSH sessions (SPEC 36).
    ssh: Option<Box<SshSession>>,
}

/// Terminal options from `config.json`: default cursor style (DECSCUSR still
/// overrides it), scrollback and word separators, plus the fixed OSC 52 and
/// kitty keyboard settings.
pub fn term_config(settings: &settings::Config) -> Config {
    Config {
        default_cursor_style: CursorStyle {
            shape: match settings.cursor.shape {
                CursorShapeConfig::Block => CursorShape::Block,
                CursorShapeConfig::Beam => CursorShape::Beam,
                CursorShapeConfig::Underline => CursorShape::Underline,
            },
            blinking: settings.cursor.blink,
        },
        scrolling_history: settings.scrollback_lines,
        semantic_escape_chars: settings.behavior.word_separators.clone(),
        // OSC 52 write-only: a remote app may set the clipboard but never
        // read it (it could steal its contents).
        osc52: Osc52::OnlyCopy,
        // `alacritty_terminal` handles the kitty push/pop/query sequences.
        kitty_keyboard: true,
        ..Config::default()
    }
}

impl TermSession {
    /// Opens a PTY of `size`, spawns the launch command in it and starts
    /// the reader and waiter threads, which report through `notifier` tagged
    /// with `tab_id`.
    pub fn spawn<N: SessionNotifier>(
        tab_id: TabId,
        launch: Launch,
        size: TermSize,
        notifier: N,
        settings: &settings::Config,
    ) -> Result<Self, Box<dyn Error>> {
        Self::start(
            tab_id,
            launch,
            size,
            Notifier::new(notifier),
            settings,
            None,
        )
    }

    /// [`Self::spawn`], or with `shared` a new connection into the grid and
    /// the blocks of an earlier session (SPEC 36).
    fn start(
        tab_id: TabId,
        launch: Launch,
        size: TermSize,
        notifier: Notifier,
        settings: &settings::Config,
        shared: Option<SharedParts>,
    ) -> Result<Self, Box<dyn Error>> {
        if launch.disconnected {
            return Ok(Self::disconnected(
                tab_id, launch, size, notifier, settings,
            )?);
        }
        let mut launch = launch;
        // `ssh` is looked for here, off the UI thread (SPEC 36).
        if let Some(ssh) = &launch.ssh
            && let Some(program) = crate::ssh::config_file::find_program(
                ssh.program.as_deref(),
                dirs::home_dir().as_deref(),
            )
            && let Some(first) = launch.command.get_argv_mut().first_mut()
        {
            *first = program.into_os_string();
        }
        let pair = native_pty_system().openpty(size.pty_size())?;
        allow_ctrl_c_in_children();
        let mut child = pair.slave.spawn_command(launch.command)?;
        // The slave end belongs to the child now; holding it would delay EOF.
        drop(pair.slave);
        let killer = child.clone_killer();
        let shell_pid = child.process_id();
        let exited = Arc::new(AtomicBool::new(false));

        let reader = pair.master.try_clone_reader()?;
        let new_writer = pair.master.take_writer()?;
        let output_pending = Arc::new(AtomicBool::new(false));
        let log_pending = Arc::new(AtomicBool::new(false));
        let win32_input = Arc::new(AtomicBool::new(false));
        let modify_other_keys = Arc::new(AtomicU8::new(0));
        let parts = match shared {
            Some(parts) => {
                *lock(&parts.writer) = new_writer;
                parts.reset(size);
                parts
            }
            None => {
                let writer: SharedWriter = Arc::new(Mutex::new(new_writer));
                SharedParts {
                    term: Arc::new(FairMutex::new(Term::new(
                        term_config(settings),
                        &size,
                        EventProxy {
                            tab_id,
                            writer: Arc::clone(&writer),
                            notifier: notifier.clone(),
                        },
                    ))),
                    writer,
                    command_log: Arc::new(Mutex::new(CommandLog::new(launch.cwd))),
                    counter: Arc::new(Mutex::new(LineCounter::default())),
                    remote_tap: Arc::new(RemoteTap::default()),
                }
            }
        };
        let SharedParts {
            term,
            writer,
            command_log,
            counter,
            remote_tap,
        } = parts;
        let save = launch.save.map(|sink| {
            let source = Arc::new(OutputSource {
                term: Arc::clone(&term),
                counter: Arc::clone(&counter),
            });
            SaveReporter::new(sink, source)
        });
        let resize_sink = save.as_ref().map(|s| s.sink.clone());

        let ssh = launch.ssh.map(|ssh| Box::new(SshSession::new(*ssh)));

        {
            let shared = ReaderShared {
                tab_id,
                term: Arc::clone(&term),
                command_log: Arc::clone(&command_log),
                output_pending: Arc::clone(&output_pending),
                log_pending: Arc::clone(&log_pending),
                win32_input: Arc::clone(&win32_input),
                modify_other_keys: Arc::clone(&modify_other_keys),
                remote_tap: Arc::clone(&remote_tap),
                notifier: notifier.clone(),
            };
            let mut scanner = MarkScanner::new(launch.nonce.clone(), local_hostname());
            if ssh.is_some() {
                scanner = scanner.remote();
            }
            let ssh_reader = ssh
                .as_ref()
                .map(|ssh| SshReader::new(ssh, launch.nonce, Arc::clone(&writer)));
            let prelude = launch.prelude;
            let ports = launch.ports;
            let reader_counter = Arc::clone(&counter);
            thread::Builder::new()
                .name("pty-reader".into())
                .spawn(move || {
                    read_loop(
                        reader,
                        &shared,
                        scanner,
                        reader_counter,
                        save,
                        prelude.as_ref(),
                        ports,
                        ssh_reader,
                    )
                })?;
        }
        {
            let command_log = Arc::clone(&command_log);
            let exited = Arc::clone(&exited);
            let ssh = ssh.as_ref().map(|ssh| Arc::clone(&ssh.shared));
            thread::Builder::new()
                .name("pty-waiter".into())
                .spawn(move || {
                    let code = match child.wait() {
                        Ok(status) => {
                            log::debug!("shell exited: {status:?}");
                            status.exit_code()
                        }
                        Err(err) => {
                            log::warn!("waiting for shell failed: {err}");
                            1
                        }
                    };
                    if let Some(ssh) = &ssh {
                        ssh.exited(code);
                    }
                    exited.store(true, Ordering::Release);
                    lock(&command_log).shell_exited();
                    notifier.notify(UserEvent::PtyExited(tab_id));
                })?;
        }

        log::debug!(
            "session started (tab {}): {}x{}",
            tab_id.0,
            size.cols,
            size.rows
        );
        Ok(Self {
            term,
            command_log,
            counter,
            log_pending,
            writer,
            master: Some(pair.master),
            shell_pid,
            exited,
            killer,
            output_pending,
            win32_input,
            modify_other_keys,
            size,
            pc_size: None,
            local_input: AtomicBool::new(false),
            remote_tap,
            resized: AtomicBool::new(false),
            resized_at: None,
            resize_count: 0,
            tab_id,
            save: resize_sink,
            ssh,
        })
    }

    /// An SSH tab restored without connecting (SPEC 36): its saved output
    /// and blocks, and no process.
    fn disconnected(
        tab_id: TabId,
        launch: Launch,
        size: TermSize,
        notifier: Notifier,
        settings: &settings::Config,
    ) -> std::io::Result<Self> {
        let writer: SharedWriter = Arc::new(Mutex::new(Box::new(std::io::sink())));
        let mut session = Self::empty(tab_id, size, notifier.clone(), writer, settings);
        session.exited.store(true, Ordering::Release);
        // Reported once after the replay, so the next snapshot keeps the
        // output of a tab that stays disconnected.
        let mut save = launch.save.map(|sink| {
            let source = Arc::new(OutputSource {
                term: Arc::clone(&session.term),
                counter: Arc::clone(&session.counter),
            });
            SaveReporter::new(sink, source)
        });
        session.save = save.as_ref().map(|save| save.sink.clone());
        session.ssh = launch.ssh.map(|ssh| {
            let mut ssh = SshSession::new(*ssh);
            ssh.restored = true;
            Box::new(ssh)
        });
        if let Some(prelude) = launch.prelude {
            let shared = ReaderShared {
                tab_id,
                term: Arc::clone(&session.term),
                command_log: Arc::clone(&session.command_log),
                output_pending: Arc::clone(&session.output_pending),
                log_pending: Arc::clone(&session.log_pending),
                win32_input: Arc::clone(&session.win32_input),
                modify_other_keys: Arc::clone(&session.modify_other_keys),
                remote_tap: Arc::clone(&session.remote_tap),
                notifier,
            };
            let counter = Arc::clone(&session.counter);
            thread::Builder::new()
                .name("pty-reader".into())
                .spawn(move || {
                    let mut state =
                        ReadState::new(MarkScanner::new(String::new(), String::new()), counter);
                    state.restore(&prelude, &shared);
                    if let Some(save) = &mut save {
                        save.output(shared.tab_id);
                    }
                    shared
                        .notifier
                        .notify(UserEvent::CommandLogChanged(shared.tab_id));
                    shared.notifier.notify(UserEvent::PtyOutput(shared.tab_id));
                })?;
        }
        Ok(session)
    }

    /// Connects an SSH tab again (SPEC 36): a new session on the same grid
    /// and blocks, built on `tab-spawn`. Answers with
    /// [`UserEvent::SshReconnected`].
    pub fn reconnect<N: SessionNotifier + 'static>(
        &self,
        launch: Launch,
        notifier: N,
        settings: settings::Config,
    ) {
        let parts = SharedParts {
            term: Arc::clone(&self.term),
            writer: Arc::clone(&self.writer),
            command_log: Arc::clone(&self.command_log),
            counter: Arc::clone(&self.counter),
            remote_tap: Arc::clone(&self.remote_tap),
        };
        let (tab_id, size) = (self.tab_id, self.size);
        let spawned = thread::Builder::new()
            .name("tab-spawn".into())
            .spawn(move || {
                let session = Self::start(
                    tab_id,
                    launch,
                    size,
                    Notifier::new(notifier.clone()),
                    &settings,
                    Some(parts),
                )
                .map(Box::new)
                .map_err(|err| err.to_string());
                notifier.notify(UserEvent::SshReconnected {
                    id: tab_id,
                    session,
                });
            });
        if let Err(err) = spawned {
            log::warn!("tab-spawn thread failed to start: {err}");
        }
    }

    /// A session without a PTY or a process (v0.17.0): the terminal of a
    /// file or diff window, which never shows its grid. Writes go nowhere.
    pub fn detached<N: SessionNotifier>(
        tab_id: TabId,
        size: TermSize,
        notifier: N,
        settings: &settings::Config,
    ) -> Self {
        let writer: SharedWriter = Arc::new(Mutex::new(Box::new(std::io::sink())));
        Self::empty(tab_id, size, Notifier::new(notifier), writer, settings)
    }

    /// A grid and an empty command log, with no process.
    fn empty(
        tab_id: TabId,
        size: TermSize,
        notifier: Notifier,
        writer: SharedWriter,
        settings: &settings::Config,
    ) -> Self {
        let term = Arc::new(FairMutex::new(Term::new(
            term_config(settings),
            &size,
            EventProxy {
                tab_id,
                writer: Arc::clone(&writer),
                notifier,
            },
        )));
        Self {
            term,
            command_log: Arc::new(Mutex::new(CommandLog::new(None))),
            counter: Arc::new(Mutex::new(LineCounter::default())),
            log_pending: Arc::new(AtomicBool::new(false)),
            writer,
            master: None,
            shell_pid: None,
            exited: Arc::new(AtomicBool::new(false)),
            killer: Box::new(NoChild),
            output_pending: Arc::new(AtomicBool::new(false)),
            win32_input: Arc::new(AtomicBool::new(false)),
            modify_other_keys: Arc::new(AtomicU8::new(0)),
            size,
            pc_size: None,
            local_input: AtomicBool::new(false),
            remote_tap: Arc::new(RemoteTap::default()),
            resized: AtomicBool::new(false),
            resized_at: None,
            resize_count: 0,
            tab_id,
            save: None,
            ssh: None,
        }
    }

    /// Spawns a new session on a dedicated background thread (`tab-spawn`) so
    /// slow shell startups never block the UI thread. Delivers
    /// [`UserEvent::TabSpawned`] or [`UserEvent::TabSpawnFailed`] via
    /// `notifier`.
    #[allow(dead_code)]
    pub fn spawn_async<N: SessionNotifier + 'static>(
        tab_id: TabId,
        profile: Profile,
        launch: Launch,
        size: TermSize,
        notifier: N,
        settings: settings::Config,
    ) {
        let profile_name = profile.name.clone();
        let initial_cwd = launch.cwd.clone();
        let fallback_notifier = notifier.clone();
        let fallback_name = profile_name.clone();
        let spawned = thread::Builder::new()
            .name("tab-spawn".into())
            .spawn(move || {
                let event =
                    match TermSession::spawn(tab_id, launch, size, notifier.clone(), &settings) {
                        Ok(session) => UserEvent::TabSpawned {
                            id: tab_id,
                            profile,
                            session: Box::new(session),
                            initial_cwd,
                        },
                        Err(err) => UserEvent::TabSpawnFailed {
                            id: tab_id,
                            profile_name,
                            error: err.to_string(),
                        },
                    };
                if !notifier.notify(event) {
                    log::debug!(
                        "event loop closed before tab {} finished spawning",
                        tab_id.0
                    );
                }
            });
        if let Err(err) = spawned {
            let _ = fallback_notifier.notify(UserEvent::TabSpawnFailed {
                id: tab_id,
                profile_name: fallback_name,
                error: format!("failed to start tab-spawn thread: {err}"),
            });
        }
    }

    /// The emulator state shared with the reader thread.
    /// Current grid size in cells.
    pub fn size(&self) -> TermSize {
        self.size
    }

    /// Number of effective PTY resizes performed on this session so far.
    pub fn resize_count(&self) -> u32 {
        self.resize_count
    }

    pub fn term(&self) -> &FairMutex<Term<EventProxy>> {
        &self.term
    }

    /// Resizes to the PC's `size`. While the phone holds the size, it is
    /// only remembered.
    pub fn resize(&mut self, size: TermSize) {
        if self.pc_size.is_some() {
            self.pc_size = Some(size);
            return;
        }
        self.apply_size(size);
    }

    /// Gives the size to the phone (SPEC 29).
    pub fn set_remote_size(&mut self, size: TermSize) {
        self.pc_size.get_or_insert(self.size);
        self.local_input.store(false, Ordering::Relaxed);
        self.apply_size(size);
    }

    /// Back to the PC's size.
    pub fn release_remote_size(&mut self) {
        if let Some(size) = self.pc_size.take() {
            self.apply_size(size);
        }
    }

    /// Whether this PC typed or pasted since the last call (and clears it).
    pub fn take_local_input(&self) -> bool {
        self.local_input.swap(false, Ordering::Relaxed)
    }

    /// Runs `f` with the grid and its count of lines in the history, read
    /// together: the reader moves both under the `Term` lock.
    pub fn with_grid<R>(&self, f: impl FnOnce(&Term<EventProxy>, u64) -> R) -> R {
        let term = self.term.lock();
        let lines_to_history = lock(&self.counter).lines_to_history();
        f(&term, lines_to_history)
    }

    /// The count of lines in the history, for a caller that holds the
    /// `Term` lock.
    pub fn lines_to_history(&self) -> u64 {
        lock(&self.counter).lines_to_history()
    }

    /// The grid, for the `remote-write` thread.
    pub fn shared_term(&self) -> Arc<FairMutex<Term<EventProxy>>> {
        Arc::clone(&self.term)
    }

    pub fn remote_tap(&self) -> Arc<RemoteTap> {
        Arc::clone(&self.remote_tap)
    }

    /// Resizes the emulator grid and the PTY. No-op if `size` is unchanged.
    fn apply_size(&mut self, size: TermSize) {
        if size == self.size {
            return;
        }
        log::debug!("resize to {}x{}", size.cols, size.rows);
        self.size = size;
        self.resize_count = self.resize_count.saturating_add(1);
        self.resized.store(true, Ordering::Relaxed);
        self.resized_at = Some(Instant::now());
        let synced = {
            let mut term = self.term.lock();
            term.resize(size);
            let lth = lock(&self.counter).sync_after_resize(&term);
            (!term.mode().contains(TermMode::ALT_SCREEN)).then(|| (lth, term.grid().history_size()))
        };
        if let Some((lines_to_history, history_size)) = synced {
            lock(&self.command_log).set_history(lines_to_history, history_size);
        }
        if let Some(save) = &self.save {
            save.resized(self.tab_id);
        }
        let Some(master) = &self.master else {
            return;
        };
        if let Err(err) = master.resize(size.pty_size()) {
            log::warn!("PTY resize to {}x{} failed: {err}", size.cols, size.rows);
        }
    }

    /// Applies the terminal options of `settings` (config reload): default
    /// cursor style, scrollback and word separators. A smaller scrollback
    /// drops the oldest lines.
    pub fn set_options(&self, settings: &settings::Config) {
        self.term.lock().set_options(term_config(settings));
    }

    /// Whether the PTY was resized less than `window` before `now`: output
    /// read meanwhile may be the console repainting its screen.
    pub fn resized_within(&self, now: Instant, window: std::time::Duration) -> bool {
        self.resized_at
            .is_some_and(|at| now.saturating_duration_since(at) < window)
    }

    /// Whether the PTY was resized since the last call (and clears it).
    pub fn take_resized(&self) -> bool {
        self.resized.swap(false, Ordering::Relaxed)
    }

    /// Sends input bytes (keyboard) to the shell.
    pub fn write(&self, bytes: &[u8]) {
        self.local_input.store(true, Ordering::Relaxed);
        self.typed();
        write_all(&self.writer, bytes);
    }

    /// Ends an SSH tab's authentication phase.
    fn typed(&self) {
        if let Some(ssh) = &self.ssh {
            ssh.shared.typed.store(true, Ordering::Release);
        }
    }

    /// Input that is not the PC's user typing: the phone's keys (SPEC 29)
    /// and focus reports.
    pub fn write_remote(&self, bytes: &[u8]) {
        self.typed();
        write_all(&self.writer, bytes);
    }

    /// Sends a large paste from a short-lived thread, so a full PTY cannot
    /// block the event loop. The writer lock is taken per chunk: keys typed
    /// meanwhile wait at most one chunk.
    pub fn write_in_background(&self, bytes: Vec<u8>) {
        self.local_input.store(true, Ordering::Relaxed);
        self.write_remote_in_background(bytes);
    }

    /// [`Self::write_in_background`] for the phone's text.
    pub fn write_remote_in_background(&self, bytes: Vec<u8>) {
        let writer = Arc::clone(&self.writer);
        let spawned = thread::Builder::new()
            .name("pty-paste".into())
            .spawn(move || {
                for chunk in bytes.chunks(PASTE_CHUNK_BYTES) {
                    write_all(&writer, chunk);
                }
            });
        if let Err(err) = spawned {
            log::warn!("paste thread failed to start: {err}");
        }
    }

    /// Terminal modes that affect key encoding.
    pub fn keyboard_mode(&self) -> KeyboardMode {
        let mode = *self.term.lock().mode();
        KeyboardMode {
            app_cursor: mode.contains(TermMode::APP_CURSOR),
            app_keypad: mode.contains(TermMode::APP_KEYPAD),
            kitty: KittyFlags::from_mode(mode),
            modify_other_keys: self.modify_other_keys.load(Ordering::Acquire),
            alt_screen: mode.contains(TermMode::ALT_SCREEN),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            win32_input: self.win32_input.load(Ordering::Acquire),
        }
    }

    /// Current terminal modes (alternate screen, mouse reporting...).
    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// Scrolls the viewport through the scrollback. Returns whether it
    /// moved, i.e. whether a redraw is needed.
    pub fn scroll(&self, scroll: Scroll) -> bool {
        scroll_term(&mut self.term.lock(), scroll)
    }

    /// Commands seen through shell integration marks.
    pub fn command_log(&self) -> &Mutex<CommandLog> {
        &self.command_log
    }

    /// The shell's cwd: the last OSC 7, or the one it was launched in.
    pub fn cwd(&self) -> Option<PathBuf> {
        // An SSH tab's paths are on the host: nothing local may use them.
        if self.ssh.is_some() {
            return None;
        }
        lock(&self.command_log).cwd().map(PathBuf::from)
    }

    /// The SSH connection of the session, if it is one.
    pub fn ssh(&self) -> Option<&SshSession> {
        self.ssh.as_deref()
    }

    pub fn ssh_mut(&mut self) -> Option<&mut SshSession> {
        self.ssh.as_deref_mut()
    }

    /// The cwd on the host, from its last `OSC 7`.
    pub fn remote_cwd(&self) -> Option<RemoteCwd> {
        let ssh = self.ssh.as_ref()?;
        let path = lock(&self.command_log)
            .cwd()?
            .to_string_lossy()
            .into_owned();
        Some(RemoteCwd {
            host: ssh.shared.cwd_host(),
            path,
        })
    }

    /// Marks the last `CommandLogChanged` as handled so the reader sends
    /// the next one.
    pub fn ack_command_log(&self) {
        self.log_pending.store(false, Ordering::Release);
    }

    /// Marks the last `PtyOutput` as handled so the reader sends the next one.
    pub fn ack_output(&self) {
        self.output_pending.store(false, Ordering::Release);
    }

    /// Terminates the child process.
    pub fn kill(&mut self) {
        if let Err(err) = self.killer.kill() {
            log::warn!("failed to kill shell: {err}");
        }
    }

    /// Ctrl+C for what runs in the shell (SPEC 14, safe close): `0x03`
    /// through the PTY (ConPTY turns it into `CTRL_C_EVENT`; on Unix the
    /// line discipline sends `SIGINT` to the foreground group), or the key
    /// records under ConPTY's win32-input-mode. On Unix also
    /// `killpg(SIGINT)` to the foreground group, for a TUI in raw mode
    /// without `ISIG`.
    pub fn interrupt(&self) {
        #[cfg(windows)]
        if self.win32_input.load(Ordering::Acquire) {
            use crate::input::win32::{LEFT_CTRL_PRESSED, Win32Key, encode_win32};
            let key = |vk, scan, unicode, down, ctrl_state| Win32Key {
                vk,
                scan,
                unicode,
                down,
                ctrl_state,
                repeat: 1,
            };
            for record in [
                key(0x11, 0x1d, 0, true, LEFT_CTRL_PRESSED),
                key(0x43, 0x2e, 3, true, LEFT_CTRL_PRESSED),
                key(0x43, 0x2e, 3, false, LEFT_CTRL_PRESSED),
                key(0x11, 0x1d, 0, false, 0),
            ] {
                self.write(&encode_win32(&record));
            }
            return;
        }
        self.write(&[0x03]);
        #[cfg(unix)]
        if let Some(group) = self
            .foreground_group()
            .filter(|&g| Some(g as u32) != self.shell_pid)
        {
            // SAFETY: plain syscall; a stale group id only fails with ESRCH.
            unsafe {
                libc::killpg(group, libc::SIGINT);
            }
        }
    }

    /// The PTY's foreground process group (Unix).
    #[cfg(unix)]
    fn foreground_group(&self) -> Option<libc::pid_t> {
        self.master.as_ref()?.process_group_leader()
    }

    /// Whether something other than the shell runs in the foreground:
    /// `Some` on Unix (the PTY's foreground group is not the shell's),
    /// `None` where the OS cannot tell (Windows).
    pub fn foreground_busy(&self) -> Option<bool> {
        #[cfg(unix)]
        {
            let group = self.foreground_group()?;
            Some(Some(group as u32) != self.shell_pid)
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    /// The shell's process id.
    pub fn shell_pid(&self) -> Option<u32> {
        self.shell_pid
    }

    /// The shell exited.
    pub fn has_exited(&self) -> bool {
        self.exited.load(Ordering::Acquire)
    }

    /// Kills the shell and closes the PTY (`ClosePseudoConsole` on Windows;
    /// closing the master sends `SIGHUP` to the session on Unix).
    pub fn close_pty(&mut self) {
        self.kill();
        self.master = None;
    }
}

/// The killer of a [`TermSession::detached`]: there is no process.
#[derive(Debug, Clone, Copy)]
struct NoChild;

impl ChildKiller for NoChild {
    fn kill(&mut self) -> std::io::Result<()> {
        Ok(())
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(NoChild)
    }
}

/// What a new connection keeps of the session before it (SPEC 36).
struct SharedParts {
    term: Arc<FairMutex<Term<EventProxy>>>,
    writer: SharedWriter,
    command_log: Arc<Mutex<CommandLog>>,
    counter: Arc<Mutex<LineCounter>>,
    remote_tap: Arc<RemoteTap>,
}

/// Leaves what a full-screen program may have set, and starts a new line.
const RECONNECT_RESET: &[u8] =
    b"\x1b[?1049l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?2004l\x1b[?1l\x1b[?25h\x1b[0m\r\n";

impl SharedParts {
    fn reset(&self, size: TermSize) {
        let mut term = self.term.lock();
        term.resize(size);
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new()
            .advance(&mut *term, RECONNECT_RESET);
        // The new pseudo console clears the screen: what is in the
        // scrollback stays.
        let mut counter = lock(&self.counter);
        counter.keep_history = true;
        counter.sync_after_resize(&term);
    }
}

/// What the reader thread shares with [`TermSession`].
struct ReaderShared {
    tab_id: TabId,
    term: Arc<FairMutex<Term<EventProxy>>>,
    command_log: Arc<Mutex<CommandLog>>,
    /// A `PtyOutput` wakeup is in flight.
    output_pending: Arc<AtomicBool>,
    /// A `CommandLogChanged` wakeup is in flight.
    log_pending: Arc<AtomicBool>,
    /// ConPTY asked for win32-input-mode.
    #[cfg_attr(not(windows), allow(dead_code))]
    win32_input: Arc<AtomicBool>,
    /// xterm `modifyOtherKeys` level (`CSI > 4 ; N m`).
    modify_other_keys: Arc<AtomicU8>,
    /// The phone's copy of the output (SPEC 29).
    remote_tap: Arc<RemoteTap>,
    notifier: Notifier,
}

/// The reader's side of the saved session (SPEC 14): one `OutputDirty` in
/// flight per tab, at most one per second.
struct SaveReporter {
    sink: OutputSink,
    source: Arc<OutputSource<EventProxy>>,
    last_sent: Option<Instant>,
}

impl SaveReporter {
    fn new(sink: OutputSink, source: Arc<OutputSource<EventProxy>>) -> Self {
        Self {
            sink,
            source,
            last_sent: None,
        }
    }

    /// New output arrived. Costs one atomic load while a report is in
    /// flight.
    fn output(&mut self, tab: TabId) {
        if self.sink.is_pending() {
            return;
        }
        let now = Instant::now();
        if self
            .last_sent
            .is_some_and(|at| now.duration_since(at) < OUTPUT_DIRTY_EVERY)
        {
            return;
        }
        self.last_sent = Some(now);
        self.sink.output_dirty(tab, Arc::clone(&self.source) as _);
    }
}

/// Most frequent `OutputDirty` from one reader. The store's debounce (2 s)
/// is longer, so output between two reports is still in the next snapshot,
/// which reads the live grid.
const OUTPUT_DIRTY_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// Reader-thread state that lives across reads.
struct ReadState {
    processor: Processor,
    scanner: MarkScanner,
    /// Shared with the `session-store` thread, which reads it holding the
    /// `Term` lock (SPEC 14); the reader only locks it holding that lock too.
    counter: Arc<Mutex<LineCounter>>,
    /// Marks found in the current read, applied after the `Term` lock is
    /// released. Reused between reads.
    marks: Vec<(Mark, AbsLine)>,
    /// `OSC 9` / `OSC 777` notifications of the current read (SPEC 14).
    notifications: Vec<(Option<String>, String)>,
    /// What an SSH session's reader takes from the current read.
    seen: Seen,
    /// History size of the primary screen at the last read.
    history_size: usize,
    /// `(lines_to_history, history_size)` last copied to the command log.
    synced: (u64, usize),
    kitty_mode: TermMode,
}

impl ReadState {
    fn new(scanner: MarkScanner, counter: Arc<Mutex<LineCounter>>) -> Self {
        Self {
            processor: Processor::new(),
            scanner,
            counter,
            marks: Vec::new(),
            notifications: Vec::new(),
            seen: Seen::default(),
            history_size: 0,
            synced: (0, 0),
            kitty_mode: TermMode::empty(),
        }
    }

    /// Feeds a restored tab's saved output and adds its blocks (SPEC 14).
    fn restore(&mut self, prelude: &Prelude, shared: &ReaderShared) {
        let text = prelude.read_output();
        let (records, output, history) = {
            let mut term = shared.term.lock();
            let mut counter = lock(&self.counter);
            let (records, output) =
                replay(prelude, &text, &mut term, &mut counter, &mut self.processor);
            self.history_size = term.grid().history_size();
            (records, output, counter.lines_to_history())
        };
        let mut log = lock(&shared.command_log);
        log.set_history(history, self.history_size);
        self.synced = (history, self.history_size);
        log.restore(records, output);
    }

    /// Feeds `bytes` to the emulator, stopping at each shell mark to take
    /// the cursor's absolute line. Returns whether the command log changed.
    fn process(&mut self, bytes: &[u8], shared: &ReaderShared) -> bool {
        let lines_to_history;
        {
            let mut term = shared.term.lock();
            let mut counter = lock(&self.counter);
            let mut tracker = LineTracker::new(&mut term, &mut counter);
            let mut from = 0;
            while let Some((end, mark)) = self.scanner.next(bytes, from) {
                self.processor.advance(&mut tracker, &bytes[from..end]);
                self.marks.push((mark, tracker.cursor_line()));
                from = end;
            }
            self.processor.advance(&mut tracker, &bytes[from..]);
            drop(tracker);
            lines_to_history = counter.lines_to_history();
            drop(counter);
            if !term.mode().contains(TermMode::ALT_SCREEN) {
                self.history_size = term.grid().history_size();
            }
            let kitty = *term.mode() & TermMode::KITTY_KEYBOARD_PROTOCOL;
            if kitty != self.kitty_mode {
                log::debug!("kitty keyboard flags: {:?} -> {kitty:?}", self.kitty_mode);
                self.kitty_mode = kitty;
            }
            // Queued under the `Term` lock, so a snapshot neither misses
            // nor repeats it (SPEC 29). One atomic load while nobody watches.
            if shared.remote_tap.active() {
                shared
                    .remote_tap
                    .feed(bytes, term.mode().contains(TermMode::ALT_SCREEN));
            }
        }
        let history = (lines_to_history, self.history_size);
        if self.marks.is_empty() && history == self.synced {
            return false;
        }
        if self
            .marks
            .iter()
            .any(|(mark, _)| matches!(mark, Mark::CommandEnd(_)))
        {
            // A live command finished: a later `clear` may wipe the
            // restored scrollback (SPEC 14).
            lock(&self.counter).keep_history = false;
        }
        let mut log = lock(&shared.command_log);
        log.set_history(history.0, history.1);
        self.synced = history;
        let mut changed = false;
        for (mark, at) in self.marks.drain(..) {
            let mark = match mark {
                Mark::Notify { title, body } => {
                    self.notifications.push((title, body));
                    continue;
                }
                Mark::Boot => {
                    self.seen.boot = true;
                    continue;
                }
                Mark::RemoteCwd { host, path } => {
                    self.seen.cwd_host = Some(host);
                    Mark::Cwd(PathBuf::from(path))
                }
                mark => mark,
            };
            self.seen.mark = true;
            changed |= log.apply(mark, at, (SystemTime::now(), Instant::now()));
        }
        changed
    }
}

/// Reader thread body. Feeds PTY bytes to the VT processor and wakes the
/// event loop, coalescing wakeups until the previous one is acknowledged.
#[allow(clippy::too_many_arguments)]
fn read_loop(
    mut reader: Box<dyn Read + Send>,
    shared: &ReaderShared,
    scanner: MarkScanner,
    counter: Arc<Mutex<LineCounter>>,
    mut save: Option<SaveReporter>,
    prelude: Option<&Prelude>,
    mut ports: Option<crate::ports::PortScanner>,
    mut ssh: Option<SshReader>,
) {
    let mut state = ReadState::new(scanner, counter);
    if let Some(prelude) = prelude {
        state.restore(prelude, shared);
        if !shared.log_pending.swap(true, Ordering::AcqRel) {
            shared
                .notifier
                .notify(UserEvent::CommandLogChanged(shared.tab_id));
        }
        if !shared.output_pending.swap(true, Ordering::AcqRel) {
            shared.notifier.notify(UserEvent::PtyOutput(shared.tab_id));
        }
    }
    let mut buf = vec![0u8; READ_BUFFER_SIZE];
    #[cfg(windows)]
    let mut win32_scanner = Win32ModeScanner::default();
    let mut mok_scanner = ModifyOtherKeysScanner::default();
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            Err(err) => {
                log::warn!("PTY read failed: {err}");
                break;
            }
        };
        #[cfg(windows)]
        if let Some(on) = win32_scanner.scan(&buf[..n])
            && shared.win32_input.swap(on, Ordering::AcqRel) != on
        {
            log::info!(
                "ConPTY win32-input-mode {}",
                if on {
                    "enabled (?9001h)"
                } else {
                    "disabled (?9001l)"
                }
            );
        }
        if let Some(level) = mok_scanner.scan(&buf[..n]) {
            shared.modify_other_keys.store(level, Ordering::Release);
        }
        let log_changed = state.process(&buf[..n], shared);
        if let Some(ssh) = &mut ssh {
            let mut seen = std::mem::take(&mut state.seen);
            seen.bytes = n;
            if ssh.wants_line() {
                let term = shared.term.lock();
                let at = lock(&state.counter).lines_to_history()
                    + u64::try_from(term.grid().cursor.point.line.0).unwrap_or(0);
                seen.line = Some((crate::ssh::auth::cursor_line(&term), at));
            }
            let mut changes = ssh.after(seen);
            ssh.scan(&buf[..n], &mut changes);
            for failure in changes.failures.drain(..) {
                shared.notifier.notify(UserEvent::SshForwardFailed {
                    id: shared.tab_id,
                    failure,
                });
            }
            if changes.state {
                shared
                    .notifier
                    .notify(UserEvent::SshStateChanged(shared.tab_id));
            }
            if changes.rejected {
                shared
                    .notifier
                    .notify(UserEvent::SshPasswordRejected(shared.tab_id));
            }
        }
        for (title, body) in state.notifications.drain(..) {
            shared.notifier.notify(UserEvent::Notify {
                tab: shared.tab_id,
                title,
                body,
            });
        }
        if let Some(ports) = &mut ports {
            ports.feed(&buf[..n]);
        }
        if let Some(save) = &mut save {
            save.output(shared.tab_id);
        }
        if log_changed
            && !shared.log_pending.swap(true, Ordering::AcqRel)
            && !shared
                .notifier
                .notify(UserEvent::CommandLogChanged(shared.tab_id))
        {
            return;
        }
        if !shared.output_pending.swap(true, Ordering::AcqRel)
            && !shared.notifier.notify(UserEvent::PtyOutput(shared.tab_id))
        {
            // Event loop is gone; nobody is listening.
            return;
        }
    }
    log::debug!("PTY reader reached EOF");
    lock(&shared.command_log).shell_exited();
    // An SSH tab needs the exit code: only the waiter reports it.
    if ssh.is_none() {
        shared.notifier.notify(UserEvent::PtyExited(shared.tab_id));
    }
}

/// `CSI ?9001h`: ConPTY asks for keys as win32 `INPUT_RECORD` sequences.
#[cfg(any(windows, test))]
const WIN32_INPUT_ON: &[u8] = b"\x1b[?9001h";
/// `CSI ?9001l`: back to plain VT input.
#[cfg(any(windows, test))]
const WIN32_INPUT_OFF: &[u8] = b"\x1b[?9001l";
/// Bytes kept between reads: one less than the sequence length, enough to
/// catch a sequence split across two reads.
#[cfg(any(windows, test))]
const WIN32_TAIL: usize = WIN32_INPUT_ON.len() - 1;

/// Finds win32-input-mode requests in PTY output, including sequences split
/// across reads. No allocations: only the last [`WIN32_TAIL`] bytes are kept.
#[cfg(any(windows, test))]
#[derive(Default)]
struct Win32ModeScanner {
    tail: [u8; WIN32_TAIL],
    tail_len: usize,
}

#[cfg(any(windows, test))]
impl Win32ModeScanner {
    /// The mode requested last in `block` (or across the boundary with the
    /// previous block), if any.
    fn scan(&mut self, block: &[u8]) -> Option<bool> {
        // A match inside `joined` straddles the boundary: neither the tail
        // nor the first WIN32_TAIL bytes of the block hold a whole sequence.
        let mut buf = [0u8; 2 * WIN32_TAIL];
        let head = block.len().min(WIN32_TAIL);
        buf[..self.tail_len].copy_from_slice(&self.tail[..self.tail_len]);
        buf[self.tail_len..self.tail_len + head].copy_from_slice(&block[..head]);
        let joined = &buf[..self.tail_len + head];

        let mut result = if self.tail_len > 0 {
            last_win32_request(joined)
        } else {
            None
        };
        if let Some(on) = last_win32_request(block) {
            result = Some(on);
        }

        // Keep the last WIN32_TAIL bytes of everything seen so far.
        let (src, keep) = if block.len() >= WIN32_TAIL {
            (block, WIN32_TAIL)
        } else {
            (joined, joined.len().min(WIN32_TAIL))
        };
        let mut tail = [0u8; WIN32_TAIL];
        tail[..keep].copy_from_slice(&src[src.len() - keep..]);
        self.tail = tail;
        self.tail_len = keep;
        result
    }
}

/// The last `?9001h`/`?9001l` in `bytes`: `Some(true)` for on.
#[cfg(any(windows, test))]
fn last_win32_request(bytes: &[u8]) -> Option<bool> {
    let mut result = None;
    for i in memchr::memchr_iter(0x1b, bytes) {
        let rest = &bytes[i..];
        if rest.starts_with(WIN32_INPUT_ON) {
            result = Some(true);
        } else if rest.starts_with(WIN32_INPUT_OFF) {
            result = Some(false);
        }
    }
    result
}

/// Longest `modifyOtherKeys` sequence (`\x1b[>4;2m`, 7 bytes); keep 6 tail bytes.
const MOK_TAIL: usize = 6;

/// Finds xterm `modifyOtherKeys` requests (`CSI > 4 ; N m` and `CSI > 4 m`) in
/// PTY output, including sequences split across reads. Zero allocations.
#[derive(Default)]
struct ModifyOtherKeysScanner {
    tail: [u8; MOK_TAIL],
    tail_len: usize,
}

impl ModifyOtherKeysScanner {
    fn scan(&mut self, block: &[u8]) -> Option<u8> {
        let mut buf = [0u8; 2 * MOK_TAIL];
        let head = block.len().min(MOK_TAIL);
        buf[..self.tail_len].copy_from_slice(&self.tail[..self.tail_len]);
        buf[self.tail_len..self.tail_len + head].copy_from_slice(&block[..head]);
        let joined = &buf[..self.tail_len + head];

        let mut result = if self.tail_len > 0 {
            last_mok_request(joined)
        } else {
            None
        };
        if let Some(level) = last_mok_request(block) {
            result = Some(level);
        }

        let (src, keep) = if block.len() >= MOK_TAIL {
            (block, MOK_TAIL)
        } else {
            (joined, joined.len().min(MOK_TAIL))
        };
        let mut tail = [0u8; MOK_TAIL];
        tail[..keep].copy_from_slice(&src[src.len() - keep..]);
        self.tail = tail;
        self.tail_len = keep;
        result
    }
}

/// The last `CSI > 4 ; N m` or `CSI > 4 m` in `bytes`.
fn last_mok_request(bytes: &[u8]) -> Option<u8> {
    let mut result = None;
    for i in memchr::memchr_iter(0x1b, bytes) {
        let rest = &bytes[i..];
        if rest.starts_with(b"\x1b[>4;2m") {
            result = Some(2);
        } else if rest.starts_with(b"\x1b[>4;1m") {
            result = Some(1);
        } else if rest.starts_with(b"\x1b[>4;0m") || rest.starts_with(b"\x1b[>4m") {
            result = Some(0);
        }
    }
    result
}

/// Scrolls `term`'s viewport; `true` if the display offset changed. An
/// unchanged offset marks no damage, so scrolling to the bottom on every
/// key costs nothing when already there.
fn scroll_term<T: EventListener>(term: &mut Term<T>, scroll: Scroll) -> bool {
    let before = term.grid().display_offset();
    term.scroll_display(scroll);
    term.grid().display_offset() != before
}

/// Windows: a process that ignores Ctrl+C (`SetConsoleCtrlHandler(NULL,
/// TRUE)`, inherited from whatever launched xlr8) passes that to the
/// processes it creates, and then ConPTY's `CTRL_C_EVENT` never stops a
/// command in the shell. Clear it before spawning so the shell gets normal
/// Ctrl+C handling. No-op elsewhere.
fn allow_ctrl_c_in_children() {
    #[cfg(windows)]
    // SAFETY: with a null handler this only changes this process's
    // ignore-Ctrl+C flag, which new processes inherit.
    unsafe {
        windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
    }
}

/// Locks `mutex`, recovering the data if a thread panicked holding it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_all(writer: &SharedWriter, bytes: &[u8]) {
    let mut writer = writer.lock().unwrap_or_else(PoisonError::into_inner);
    if let Err(err) = writer.write_all(bytes).and_then(|()| writer.flush()) {
        log::warn!("PTY write failed: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default `scrollback_lines`.
    const SCROLLBACK_LINES: usize = 10_000;

    #[test]
    fn term_config_follows_settings() {
        let mut settings = settings::Config::default();
        settings.cursor.shape = CursorShapeConfig::Beam;
        settings.cursor.blink = true;
        settings.scrollback_lines = 100;
        settings.behavior.word_separators = " ".to_owned();
        let config = term_config(&settings);
        assert_eq!(config.default_cursor_style.shape, CursorShape::Beam);
        assert!(config.default_cursor_style.blinking);
        assert_eq!(config.scrolling_history, 100);
        assert_eq!(config.semantic_escape_chars, " ");
        assert_eq!(config.osc52, Osc52::OnlyCopy);
        assert!(config.kitty_keyboard);
    }

    #[test]
    fn default_term_config_matches_v0_4_0() {
        let config = term_config(&settings::Config::default());
        assert_eq!(config.default_cursor_style.shape, CursorShape::Block);
        assert!(!config.default_cursor_style.blinking);
        assert_eq!(config.scrolling_history, SCROLLBACK_LINES);
        assert_eq!(
            config.semantic_escape_chars,
            alacritty_terminal::term::SEMANTIC_ESCAPE_CHARS
        );
    }

    const CELL: CellMetrics = CellMetrics {
        width: 9.0,
        height: 18.0,
        baseline: 14.0,
        underline_pos: 16.0,
        underline_thickness: 1.0,
        strikeout_pos: 10.0,
    };

    /// A `Term` of 10x5 with `lines` lines printed into it.
    fn term_with_lines(lines: usize) -> Term<alacritty_terminal::event::VoidListener> {
        let config = Config {
            scrolling_history: SCROLLBACK_LINES,
            ..Config::default()
        };
        let size = TermSize { cols: 10, rows: 5 };
        let mut term = Term::new(config, &size, alacritty_terminal::event::VoidListener);
        let mut processor: Processor = Processor::new();
        for i in 0..lines {
            processor.advance(&mut term, format!("{i}\r\n").as_bytes());
        }
        term
    }

    #[test]
    fn scroll_moves_through_history_and_back() {
        let mut term = term_with_lines(100);
        assert!(scroll_term(&mut term, Scroll::PageUp));
        // A page is one screen height.
        assert_eq!(term.grid().display_offset(), 5);
        assert!(scroll_term(&mut term, Scroll::Top));
        assert_eq!(term.grid().display_offset(), term.grid().history_size());
        assert!(scroll_term(&mut term, Scroll::Bottom));
        assert_eq!(term.grid().display_offset(), 0);
        // Already at the bottom: nothing moves, no redraw.
        assert!(!scroll_term(&mut term, Scroll::Bottom));
    }

    #[test]
    fn scrollback_keeps_scrollback_lines() {
        let term = term_with_lines(SCROLLBACK_LINES + 500);
        assert_eq!(term.grid().history_size(), SCROLLBACK_LINES);
    }

    /// Records the events a `Term` sends.
    #[derive(Clone, Default)]
    struct Recorder(std::sync::Arc<Mutex<Vec<String>>>);

    impl EventListener for Recorder {
        fn send_event(&self, event: Event) {
            let text = match event {
                Event::ClipboardStore(_, text) => format!("store {text}"),
                Event::ClipboardLoad(..) => "load".to_owned(),
                _ => return,
            };
            self.0.lock().unwrap().push(text);
        }
    }

    #[test]
    fn osc52_is_write_only() {
        let config = Config {
            osc52: Osc52::OnlyCopy,
            ..Config::default()
        };
        let recorder = Recorder::default();
        let mut term = Term::new(config, &TermSize { cols: 10, rows: 3 }, recorder.clone());
        let mut processor: Processor = Processor::new();
        // "aG9sYQ==" is base64 for "hola".
        processor.advance(&mut term, b"\x1b]52;c;aG9sYQ==\x07");
        processor.advance(&mut term, b"\x1b]52;c;?\x07");
        assert_eq!(*recorder.0.lock().unwrap(), ["store hola"]);
    }

    #[test]
    fn win32_mode_found_in_one_block() {
        let mut scanner = Win32ModeScanner::default();
        assert_eq!(scanner.scan(b"abc\x1b[?9001h\x1b[?1004h"), Some(true));
        assert_eq!(scanner.scan(b"plain output"), None);
        assert_eq!(scanner.scan(b"\x1b[?9001l"), Some(false));
    }

    #[test]
    fn win32_mode_last_request_wins() {
        let mut scanner = Win32ModeScanner::default();
        assert_eq!(scanner.scan(b"\x1b[?9001h..\x1b[?9001l"), Some(false));
    }

    #[test]
    fn win32_mode_split_across_blocks() {
        for split in 1..WIN32_INPUT_ON.len() {
            let mut scanner = Win32ModeScanner::default();
            let mut first = b"some output ".to_vec();
            first.extend_from_slice(&WIN32_INPUT_ON[..split]);
            let mut second = WIN32_INPUT_ON[split..].to_vec();
            second.extend_from_slice(b" more");
            assert_eq!(scanner.scan(&first), None, "split {split}");
            assert_eq!(scanner.scan(&second), Some(true), "split {split}");
        }
    }

    #[test]
    fn win32_mode_split_over_one_byte_blocks() {
        let mut scanner = Win32ModeScanner::default();
        let found: Vec<bool> = WIN32_INPUT_OFF
            .iter()
            .filter_map(|byte| scanner.scan(std::slice::from_ref(byte)))
            .collect();
        assert_eq!(found, [false]);
    }

    #[test]
    fn win32_mode_ignores_other_private_modes() {
        let mut scanner = Win32ModeScanner::default();
        assert_eq!(scanner.scan(b"\x1b[?900h\x1b[?90011h"), None);
    }

    #[test]
    fn only_the_exact_sentinel_title_ends_the_bench() {
        assert!(is_bench_done("xlr8-bench-done"));
        assert!(!is_bench_done("xlr8-bench-done "));
        assert!(!is_bench_done("pwsh"));
        assert!(!is_bench_done(""));
    }

    /// Longest wait for an event; only keeps a broken test from hanging.
    const EVENT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

    /// Waits until the shell shows its prompt: the text left of the cursor
    /// ends like one, so the shell is reading its input.
    fn wait_for_prompt(session: &TermSession, rx: &std::sync::mpsc::Receiver<UserEvent>) {
        use alacritty_terminal::index::Column;
        let deadline = std::time::Instant::now() + EVENT_TIMEOUT;
        loop {
            let line: String = {
                let term = session.term().lock();
                let cursor = term.grid().cursor.point;
                let row = &term.grid()[cursor.line];
                (0..cursor.column.0).map(|col| row[Column(col)].c).collect()
            };
            if line.trim_end().ends_with(['>', '$', '#', '%', '\u{276f}']) {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no prompt; cursor line: {line:?}"
            );
            // Wakes on output; the timeout only bounds the poll.
            let _ = rx.recv_timeout(std::time::Duration::from_millis(50));
            session.ack_output();
        }
    }

    /// Waits for an event matching `pred` on `rx`.
    fn wait_for(
        rx: &std::sync::mpsc::Receiver<UserEvent>,
        mut pred: impl FnMut(&UserEvent) -> bool,
    ) -> Option<UserEvent> {
        let deadline = std::time::Instant::now() + EVENT_TIMEOUT;
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(event) if pred(&event) => return Some(event),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }

    #[test]
    fn session_runs_without_a_window_and_reports_exit() {
        let (tx, rx) = std::sync::mpsc::channel();
        let size = TermSize { cols: 80, rows: 24 };
        let tab_id = TabId(1);
        let mut session = TermSession::spawn(
            tab_id,
            Launch::classic(
                crate::shell::profiles::resolve_startup(
                    None,
                    &settings::Config::default(),
                    &mut Vec::new(),
                )
                .command_builder(None),
            ),
            size,
            tx,
            &settings::Config::default(),
        )
        .expect("default shell starts");
        wait_for_prompt(&session, &rx);
        session.write(b"exit\r");
        let exited = wait_for(
            &rx,
            |e| matches!(e, UserEvent::PtyExited(id) if *id == tab_id),
        );
        session.kill();
        assert!(exited.is_some(), "no PtyExited after exit");
    }

    #[test]
    fn spawn_async_reports_failure_for_missing_command() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tab_id = TabId(42);
        let profile = Profile {
            name: "Broken".to_owned(),
            command: PathBuf::from("xlr8-nonexistent-shell-binary-xyz"),
            args: Vec::new(),
            env: Default::default(),
            cwd: None,
            icon: None,
            integration: settings::IntegrationMode::Off,
            detected: false,
            hidden: false,
            ssh: None,
        };
        let launch = Launch::classic(profile.command_builder(None));
        TermSession::spawn_async(
            tab_id,
            profile,
            launch,
            TermSize { cols: 80, rows: 24 },
            tx,
            settings::Config::default(),
        );
        let event = wait_for(&rx, |e| {
            matches!(
                e,
                UserEvent::TabSpawnFailed {
                    id,
                    profile_name,
                    ..
                } if *id == tab_id && profile_name == "Broken"
            )
        });
        assert!(event.is_some(), "expected TabSpawnFailed event");
    }

    const REPLAY_NONCE: &str = "6f1c0de2a9b84e57";

    /// Output of a bash session with the xlr8 script, as the PTY delivers
    /// it: `echo hi`, `false`, `cd /tmp`, an empty line, `seq 100` and a
    /// forged `633;E` printed by `cat`.
    fn bash_session() -> Vec<u8> {
        let osc = |payload: &str| format!("\x1b]{payload}\x07");
        let prompt = |cwd: &str| {
            format!(
                "{}{}\x1b[32mme@box\x1b[0m:\x1b[34m{cwd}\x1b[0m$ {}",
                osc(&format!("7;file://{cwd_url}", cwd_url = cwd_url(cwd))),
                osc("133;A"),
                osc("133;B"),
            )
        };
        let run = |echo: &str, text: &str, output: &str, exit: i32| {
            format!(
                "{echo}\r\n{}{}{output}{}",
                osc(&format!("633;E;{text};{REPLAY_NONCE}")),
                osc("133;C"),
                osc(&format!("133;D;{exit}")),
            )
        };
        let seq: String = (1..=100).map(|i| format!("{i}\r\n")).collect();
        let mut out = String::new();
        out += &prompt("/home/me");
        out += &run("echo hi", "echo hi", "hi\r\n", 0);
        out += &prompt("/home/me");
        out += &run("false", "false", "", 1);
        out += &prompt("/home/me");
        out += &run("cd /tmp", "cd /tmp", "", 0);
        out += &prompt("/tmp");
        // Empty line: bash prints a new prompt without E, C or D.
        out += "\r\n";
        out += &prompt("/tmp");
        out += &run("seq 100", "seq 100", &seq, 0);
        out += &prompt("/tmp");
        out += &run(
            "cat evil.txt",
            "cat evil.txt",
            "\x1b]633;E;rm -rf /;nonce-falso\x07\r\n",
            0,
        );
        out += &prompt("/tmp");
        out.into_bytes()
    }

    /// `file://` URL path for `cwd` as the shell would send it.
    fn cwd_url(cwd: &str) -> String {
        if cfg!(windows) {
            format!("/C:{cwd}")
        } else {
            cwd.to_owned()
        }
    }

    fn local_path(cwd: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:{}", cwd.replace('/', "\\")))
        } else {
            PathBuf::from(cwd)
        }
    }

    /// Yields one chunk per `read`, like a PTY.
    struct ChunkReader(std::collections::VecDeque<Vec<u8>>);

    impl Read for ChunkReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let Some(chunk) = self.0.pop_front() else {
                return Ok(0);
            };
            let n = chunk.len().min(buf.len());
            buf[..n].copy_from_slice(&chunk[..n]);
            if n < chunk.len() {
                self.0.push_front(chunk[n..].to_vec());
            }
            Ok(n)
        }
    }

    /// Runs the reader thread body over `chunks` on a 80x24 terminal.
    fn replay(
        chunks: Vec<Vec<u8>>,
    ) -> (
        Vec<crate::shell::record::CommandRecord>,
        Option<PathBuf>,
        Vec<UserEvent>,
    ) {
        let (tx, rx) = std::sync::mpsc::channel();
        let notifier = Notifier::new(tx);
        let writer: SharedWriter = Arc::new(Mutex::new(Box::new(std::io::sink())));
        let tab_id = TabId(1);
        let term = Term::new(
            term_config(&settings::Config::default()),
            &TermSize { cols: 80, rows: 24 },
            EventProxy {
                tab_id,
                writer,
                notifier: notifier.clone(),
            },
        );
        let shared = ReaderShared {
            tab_id,
            term: Arc::new(FairMutex::new(term)),
            command_log: Arc::new(Mutex::new(CommandLog::new(Some(local_path("/start"))))),
            output_pending: Arc::new(AtomicBool::new(false)),
            log_pending: Arc::new(AtomicBool::new(false)),
            win32_input: Arc::new(AtomicBool::new(false)),
            modify_other_keys: Arc::new(AtomicU8::new(0)),
            remote_tap: Arc::new(RemoteTap::default()),
            notifier,
        };
        let scanner = MarkScanner::new(REPLAY_NONCE.to_owned(), "box".to_owned());
        read_loop(
            Box::new(ChunkReader(chunks.into())),
            &shared,
            scanner,
            Arc::new(Mutex::new(LineCounter::default())),
            None,
            None,
            None,
            None,
        );
        let log = lock(&shared.command_log);
        let records = log.records().iter().cloned().collect();
        let cwd = log.cwd().map(PathBuf::from);
        (records, cwd, rx.try_iter().collect())
    }

    fn assert_bash_records(records: &[crate::shell::record::CommandRecord]) {
        use crate::shell::record::CommandState;
        let summary: Vec<_> = records
            .iter()
            .map(|r| (r.id, r.command.as_deref(), r.exit_code, r.state))
            .collect();
        assert_eq!(
            summary,
            [
                (1, Some("echo hi"), Some(0), CommandState::Succeeded),
                (2, Some("false"), Some(1), CommandState::Failed),
                (3, Some("cd /tmp"), Some(0), CommandState::Succeeded),
                (4, Some("seq 100"), Some(0), CommandState::Succeeded),
                (5, Some("cat evil.txt"), Some(0), CommandState::Succeeded),
            ]
        );
        // `echo hi`: prompt and input on line 0, output on line 1 after the
        // echoed Enter, end after "hi".
        assert_eq!(
            records[0].lines,
            crate::shell::record::LineRange {
                prompt: AbsLine(0),
                input: Some(AbsLine(0)),
                output: AbsLine(1),
                end: Some(AbsLine(2)),
            }
        );
        // Each command starts on the line after the previous one ended; the
        // empty line before `seq 100` takes one more.
        assert_eq!(records[1].lines.prompt, AbsLine(2));
        assert_eq!(records[2].lines.prompt, AbsLine(3));
        assert_eq!(records[3].lines.prompt, AbsLine(5));
        // 100 lines of output, across the 24-row screen into the history.
        let seq = &records[3].lines;
        assert_eq!(seq.end.map(|end| end.0 - seq.output.0), Some(100));
        assert_eq!(records[4].lines.prompt, seq.end.unwrap_or(AbsLine(0)));
        assert_eq!(
            records[2].cwd.as_deref(),
            Some(local_path("/home/me").as_path())
        );
        assert_eq!(
            records[3].cwd.as_deref(),
            Some(local_path("/tmp").as_path())
        );
        assert!(records.iter().all(|r| r.duration.is_some()));
    }

    #[test]
    fn replayed_bash_session_builds_the_records() {
        let bytes = bash_session();
        let (records, cwd, events) = replay(vec![bytes.clone()]);
        assert_bash_records(&records);
        assert_eq!(cwd, Some(local_path("/tmp")));
        // Coalesced: never acknowledged, so a single wakeup.
        let changes = events
            .iter()
            .filter(|e| matches!(e, UserEvent::CommandLogChanged(TabId(1))))
            .count();
        assert_eq!(changes, 1);
        assert!(matches!(
            events.last(),
            Some(UserEvent::PtyExited(TabId(1)))
        ));

        // The same bytes split into small reads give the same records.
        for size in [1, 7, 64] {
            let chunks = bytes.chunks(size).map(<[u8]>::to_vec).collect();
            let (split, _, _) = replay(chunks);
            assert_bash_records(&split);
        }
    }

    #[test]
    fn classic_session_accepts_no_command_text() {
        let mut bytes = bash_session();
        bytes.extend_from_slice(b"\x1b]133;C\x07");
        // Same output, but the session was launched without a nonce.
        let mut scanner = MarkScanner::new(String::new(), "box".to_owned());
        let mut found = Vec::new();
        let mut from = 0;
        while let Some((end, mark)) = scanner.next(&bytes, from) {
            found.push(mark);
            from = end;
        }
        assert!(!found.iter().any(|m| matches!(m, Mark::CommandText(_))));
        assert!(found.contains(&Mark::OutputStart));
    }

    #[test]
    fn shell_exit_interrupts_the_running_record() {
        let bytes = b"\x1b]133;A\x07$ \x1b]133;B\x07sleep 30\r\n\x1b]133;C\x07".to_vec();
        let (records, _, _) = replay(vec![bytes]);
        assert_eq!(
            records.last().map(|r| r.state),
            Some(crate::shell::record::CommandState::Interrupted)
        );
    }

    #[test]
    fn term_size_floors_to_whole_cells() {
        assert_eq!(
            TermSize::from_pixels(1024, 640, CELL, 0.0, ViewportInsets::default()),
            TermSize {
                cols: 113,
                rows: 35
            }
        );
    }

    #[test]
    fn term_size_is_at_least_one_cell() {
        assert_eq!(
            TermSize::from_pixels(0, 5, CELL, 0.0, ViewportInsets::default()),
            TermSize { cols: 1, rows: 1 }
        );
        assert_eq!(
            TermSize::from_pixels(6, 6, CELL, 4.0, ViewportInsets::default()),
            TermSize { cols: 1, rows: 1 }
        );
    }

    #[test]
    fn term_size_subtracts_padding() {
        // 1024 - 8 = 1016 → 112 cols; 640 - 8 = 632 → 35 rows.
        assert_eq!(
            TermSize::from_pixels(1024, 640, CELL, 4.0, ViewportInsets::default()),
            TermSize {
                cols: 112,
                rows: 35
            }
        );
        // 1.5x: 6 px padding; 1536 - 12 = 1524 / 9 → 169; 960 - 12 = 948 / 18 → 52.
        assert_eq!(
            TermSize::from_pixels(1536, 960, CELL, 6.0, ViewportInsets::default()),
            TermSize {
                cols: 169,
                rows: 52
            }
        );
    }

    #[test]
    fn term_size_subtracts_viewport_insets() {
        let insets = ViewportInsets {
            left: 240.0,
            top: 34.0,
            bottom: 26.0,
            right: 0.0,
        };
        // 1024 - 240 - 8 = 776 / 9 → 86 cols; 640 - 60 - 8 = 572 / 18 → 31 rows.
        assert_eq!(
            TermSize::from_pixels(1024, 640, CELL, 4.0, insets),
            TermSize { cols: 86, rows: 31 }
        );
        // Insets exceeding window dimensions clamp to at least 1×1.
        assert_eq!(
            TermSize::from_pixels(200, 50, CELL, 4.0, insets),
            TermSize { cols: 1, rows: 1 }
        );
    }
}
