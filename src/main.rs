//! xlr8 — a blazing fast terminal emulator.
//!
//! `xlr8` opens the terminal window; `xlr8 --export-settings <path>` and
//! `xlr8 --import-settings <path>` transfer the settings without a window;
//! `xlr8 --bench` runs the throughput bench; `xlr8 --bench drawing` the
//! drawing characters bench (SPEC 11); `xlr8 --bench typing` the
//! key-to-present latency bench (SPEC 12); `xlr8 --bench files` the file
//! explorer, viewer and diff bench (SPEC 13); `xlr8 --bench session` the
//! saved session bench (SPEC 14).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ai;
mod api;
mod app;
mod app_state;
mod bench;
mod bench_api;
mod bench_extensions;
mod bench_interact;
mod bench_project;
mod bench_remote;
mod bench_scm;
mod bench_session;
#[cfg(feature = "sql")]
mod bench_sql;
mod bindings;
mod blocks;
mod browser;
mod clipboard;
#[cfg(test)]
mod compat_tests;
mod config;
mod editor;
mod encoding;
mod event;
mod extensions;
mod fast_hash;
mod files;
mod git;
mod history;
mod input;
mod key_select;
mod links;
mod lint;
mod localtime;
mod lsp;
#[cfg(target_os = "macos")]
mod macos_quit;
mod markdown;
mod media;
mod notifications;
mod packed;
mod persist;
mod pointer;
mod ports;
mod project;
mod project_search;
mod pty_writer;
mod remote;
mod renderer;
mod restore;
mod scm;
mod scroll;
mod search;
mod session;
mod shell;
mod shutdown;
mod smooth;
#[cfg(feature = "sql")]
mod sql;
mod ssh;
mod suggest;
mod tabs;
mod ui;
mod update;
mod usage;
mod utilities;
mod vault;
mod yaml;

use std::path::{Path, PathBuf};
use std::time::Instant;

use winit::event_loop::{ControlFlow, EventLoop};

use crate::app::{App, BenchRun};
use crate::bench::BenchKind;
use crate::config::Settings;
use crate::config::paths::Paths;
use crate::event::UserEvent;
use crate::extensions::ExtensionSet;
use crate::ui::settings::worker::SettingsWorker;

/// A panic ends the process, except on `media-worker`: there it is a file a
/// decoder cannot take, and the terminals must survive it (SPEC 23).
fn abort_on_panic_outside_media() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        if std::thread::current().name() != Some(media::worker::THREAD) {
            std::process::abort();
        }
    }));
}

fn main() -> Result<(), winit::error::EventLoopError> {
    bench::mark_process_start();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,xlr8=info"))
        .init();
    abort_on_panic_outside_media();
    let (bench, bench_extensions, profile) = match parse_args(std::env::args().skip(1)) {
        Ok(Command::Run {
            bench,
            extensions,
            profile,
        }) => (bench, extensions, profile),
        Ok(Command::ListProfiles { profile }) => {
            attach_parent_console();
            list_profiles(profile.as_deref());
            std::process::exit(0)
        }
        Ok(Command::Export(out)) => {
            std::process::exit(run_cli(|paths| export_settings(paths, &out)))
        }
        Ok(Command::Import(src)) => {
            std::process::exit(run_cli(|paths| import_settings(paths, &src)))
        }
        Err(err) => {
            attach_parent_console();
            eprintln!("xlr8: {err}");
            std::process::exit(1);
        }
    };
    let bench_kind = bench;
    if bench_kind == Some(BenchKind::Perf) {
        bench::record_rss_steps();
    }
    let bench = if let Some(kind) = bench {
        match bench::prepare_file(kind) {
            Ok(file) if kind == BenchKind::Files => match bench::prepare_files_repo() {
                Ok(repo) => Some(BenchRun::new(kind, file).with_files_repo(repo)),
                Err(err) => {
                    log::error!("bench: cannot create the files bench repo: {err}");
                    std::process::exit(1);
                }
            },
            Ok(file) => Some(BenchRun::new(kind, file)),
            Err(err) => {
                log::error!("bench: cannot prepare the bench file: {err}");
                std::process::exit(1);
            }
        }
    } else {
        None
    };
    let loaded_at = std::time::SystemTime::now();
    let (paths, mut settings) = load_settings();
    // `--bench session` (SPEC 14): a synthetic session in a temp folder,
    // restored at startup and saved every second; never the user's.
    let bench_session = (bench_kind == Some(BenchKind::Session)).then(|| {
        let profile =
            shell::profiles::resolve_startup(None, &settings.config, true, &mut Vec::new()).name;
        match bench_session::prepare(&profile) {
            Ok(session) => session,
            Err(err) => {
                log::error!("bench: cannot write the synthetic session: {err}");
                std::process::exit(1);
            }
        }
    });
    if bench_session.is_some() {
        settings.config.session.max_save_delay_secs = 1;
    }
    // Local state (SPEC 12): tiny, read once; not used by `--bench`.
    let state_file = paths
        .as_ref()
        .filter(|_| bench.is_none())
        .map(|paths| paths.state_file());
    let mut app_state = state_file
        .as_deref()
        .map(app_state::AppState::load)
        .unwrap_or_default();
    // The extensions that are on (SPEC 42): decided before `config-init`
    // writes a config.json, which tells a new installation from an update.
    // The benches use the ones of `--extensions` and write nothing.
    let extensions = match &paths {
        Some(paths) if bench.is_none() => {
            let home = std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(PathBuf::from);
            extensions::migrate::begin(paths, app_state.extensions_migrated, home.as_deref())
        }
        // It measures those one by one, from none.
        _ if bench_kind == Some(BenchKind::Extensions) => {
            extensions::migrate::Startup::settled(ExtensionSet::default())
        }
        _ => extensions::migrate::Startup::settled(bench_extensions),
    };
    if extensions.step == extensions::migrate::Step::Mark {
        app_state.extensions_migrated = true;
        if let Some(path) = &state_file {
            app_state.save_in_background(path.clone());
        }
    }
    // First run (directories, schemas, minimal config.json) off the startup path.
    if let Some(paths) = &paths {
        config::init::spawn(paths.clone());
    }
    // Session ownership (SPEC 14): only the instance holding the lock
    // restores and saves the session. Held until `main` returns; the OS
    // releases it if the process dies. `--bench` never touches the session.
    let session_lock = paths
        .as_ref()
        .filter(|_| bench.is_none())
        .and_then(|paths| acquire_session_lock(&paths.session_lock()));
    let data_dir = paths.as_ref().map(|paths| paths.data_dir.clone());
    // `--bench api` (SPEC 28): its own data folder and server; the usage
    // meters would add redraws of their own.
    let api_bench = (bench_kind == Some(BenchKind::Api)).then(|| {
        settings.config.ui.show_app_usage = false;
        bench_api::prepare().unwrap_or_else(|err| {
            log::error!("bench: cannot prepare the API bench: {err}");
            std::process::exit(1);
        })
    });
    let data_dir = api_bench.as_ref().map(|b| b.data_dir.clone()).or(data_dir);
    // `--bench project` (SPEC 32): a generated project and its own data.
    let project_bench = (bench_kind == Some(BenchKind::Project)).then(|| {
        settings.config.ui.show_app_usage = false;
        bench_project::prepare().unwrap_or_else(|err| {
            log::error!("bench: cannot prepare the project bench: {err}");
            std::process::exit(1);
        })
    });
    // `--bench workspace` (SPEC 35): the same project and its own data.
    let workspace_bench = (bench_kind == Some(BenchKind::Workspace)).then(|| {
        settings.config.ui.show_app_usage = false;
        bench_project::prepare().unwrap_or_else(|err| {
            log::error!("bench: cannot prepare the workspace bench: {err}");
            std::process::exit(1);
        })
    });
    // `--bench extensions` (SPEC 42): data for each one, and none on yet. The
    // options of the user that change what they do are left out.
    let extensions_bench = (bench_kind == Some(BenchKind::Extensions)).then(|| {
        settings.config.ui.show_app_usage = false;
        settings.config.remote = Default::default();
        settings.config.browser.embedded = true;
        settings.config.code_editor.lsp = Default::default();
        settings.config.code_editor.linters = Default::default();
        bench_extensions::prepare().unwrap_or_else(|err| {
            log::error!("bench: cannot prepare the extensions bench: {err}");
            std::process::exit(1);
        })
    });
    // `--bench interact` (SPEC 43): a generated project, and the options as
    // they come.
    let interact_bench = (bench_kind == Some(BenchKind::Interact)).then(|| {
        settings.config = config::Config::default();
        settings.config.ui.show_app_usage = false;
        bench_interact::prepare().unwrap_or_else(|err| {
            log::error!("bench: cannot prepare the interactions bench: {err}");
            std::process::exit(1);
        })
    });
    // `--bench scm` (SPEC 43), the same with a repository of its own.
    let scm_bench = (bench_kind == Some(BenchKind::Scm)).then(|| {
        settings.config = config::Config::default();
        settings.config.ui.show_app_usage = false;
        bench_scm::prepare().unwrap_or_else(|err| {
            log::error!("bench: cannot prepare the Source Control bench: {err}");
            std::process::exit(1);
        })
    });
    let data_dir = scm_bench.as_ref().map(|b| b.data_dir.clone()).or(data_dir);
    let data_dir = interact_bench
        .as_ref()
        .map(|b| b.data_dir.clone())
        .or(data_dir);
    let data_dir = extensions_bench
        .as_ref()
        .map(|b| b.api.data_dir.clone())
        .or(data_dir);
    // `--bench sql` (SPEC 37): a generated database and its own connections.
    #[cfg(feature = "sql")]
    let sql_bench = (bench_kind == Some(BenchKind::Sql)).then(|| {
        settings.config.ui.show_app_usage = false;
        bench_sql::prepare().unwrap_or_else(|err| {
            log::error!("bench: cannot prepare the SQL bench: {err}");
            std::process::exit(1);
        })
    });
    #[cfg(feature = "sql")]
    let data_dir = sql_bench.as_ref().map(|b| b.data_dir.clone()).or(data_dir);
    let data_dir = project_bench
        .as_ref()
        .or(workspace_bench.as_ref())
        .map(|b| b.data_dir.clone())
        .or(data_dir);
    let themes_dir = paths.as_ref().map(|paths| paths.themes_dir());
    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    // Cmd+Q and the system's quit requests close like the window's button.
    #[cfg(target_os = "macos")]
    {
        let proxy = event_loop.create_proxy();
        if let Err(err) =
            macos_quit::install(move || proxy.send_event(UserEvent::QuitRequested).is_ok())
        {
            log::warn!("Cmd+Q will not close safely: {err}");
        }
    }
    // History and statistics load on their own thread: startup never waits.
    let history_store = paths.as_ref().filter(|_| bench.is_none()).map(|paths| {
        spawn_history_store(
            paths,
            settings.config.history.max_entries,
            event_loop.create_proxy(),
        )
    });
    // Writes from the settings screen (SPEC 10) never run on the UI thread.
    let settings_worker = paths
        .as_ref()
        .filter(|_| bench.is_none())
        .and_then(|paths| {
            let proxy = event_loop.create_proxy();
            SettingsWorker::spawn(paths.clone(), move |event| proxy.send_event(event).is_ok())
        });
    // The session to restore (SPEC 14): read once (it is small), only by the
    // instance that owns it and with `session.restore`.
    let startup_session = match &bench_session {
        Some(session) => (Some(Box::new(session.file.clone())), None),
        None => paths
            .as_ref()
            .filter(|_| session_lock.is_some() && settings.config.session.restore)
            .map(|paths| restore::model::read_for_startup(&paths.session_file()))
            .unwrap_or_default(),
    };
    // The saved session (SPEC 14): only the instance that owns it.
    let store_config = match &bench_session {
        Some(session) => Some(restore::store::StoreConfig {
            session_file: session.session_file(),
            session_dir: session.session_dir(),
        }),
        None => paths
            .as_ref()
            .filter(|_| session_lock.is_some())
            .map(|paths| restore::store::StoreConfig {
                session_file: paths.session_file(),
                session_dir: paths.session_dir(),
            }),
    };
    let session_store =
        store_config.and_then(|config| spawn_session_store(config, event_loop.create_proxy()));
    let bench = match bench_session {
        Some(session) => bench.map(|run| run.with_session(session)),
        None => bench,
    };
    let bench = match api_bench {
        Some(api) => bench.map(|run| run.with_api(api)),
        None => bench,
    };
    let bench = match extensions_bench {
        Some(data) => bench.map(|run| run.with_extensions(data, bench_extensions)),
        None => bench,
    };
    let bench = match scm_bench {
        Some(data) => bench.map(|run| run.with_scm(data)),
        None => bench,
    };
    let bench = match interact_bench {
        Some(data) => bench.map(|run| run.with_interact(data)),
        None => bench,
    };
    let bench = match project_bench {
        Some(project) => bench.map(|run| run.with_project(project)),
        None => bench,
    };
    let bench = match workspace_bench {
        Some(data) => bench.map(|run| run.with_workspace(data)),
        None => bench,
    };
    #[cfg(feature = "sql")]
    let bench = match sql_bench {
        Some(data) => bench.map(|run| run.with_sql(data)),
        None => bench,
    };
    if let Some(paths) = &paths {
        config::watcher::spawn(paths.clone(), loaded_at, event_loop.create_proxy());
    }
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App::new(
        event_loop.create_proxy(),
        bench,
        settings,
        profile,
        data_dir,
        themes_dir,
        history_store,
        settings_worker,
        app_state,
        state_file,
        session_store,
        startup_session,
        extensions,
        paths,
    );
    let result = event_loop.run_app(&mut app);
    drop(session_lock);
    result
}

/// Starts the `session-store` thread (SPEC 14); its answers reach the UI
/// thread as `UserEvent::SessionSaved` / `SessionCleared`.
fn spawn_session_store(
    config: restore::store::StoreConfig,
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
) -> Option<restore::store::SessionStore> {
    use restore::store::{SessionStore, StoreEvent};
    let store = SessionStore::spawn(config, move |event| {
        let _ = proxy.send_event(match event {
            StoreEvent::Saved => UserEvent::SessionSaved,
            StoreEvent::Cleared => UserEvent::SessionCleared,
        });
    });
    match store {
        Ok(store) => Some(store),
        Err(err) => {
            log::warn!("session: cannot start the session-store thread: {err}");
            None
        }
    }
}

/// Takes `session.lock`; `None` (logged) when another instance owns the
/// session or the lock cannot be taken.
fn acquire_session_lock(path: &Path) -> Option<restore::lock::InstanceLock> {
    match restore::lock::acquire(path) {
        Ok(lock) => Some(lock),
        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
            log::info!(
                "session: another xlr8 instance owns the session; this one starts clean and does not save it"
            );
            None
        }
        Err(err) => {
            log::warn!(
                "session: cannot take {} ({err}); this instance starts clean and does not save the session",
                path.display()
            );
            None
        }
    }
}

/// Starts the `history-store` thread; its data reaches the UI thread as
/// `UserEvent::HistoryLoaded`.
fn spawn_history_store(
    paths: &Paths,
    max_entries: usize,
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
) -> history::store::HistoryStore {
    let config =
        history::store::StoreConfig::new(paths.history_file(), paths.stats_file(), max_entries);
    history::store::HistoryStore::spawn(config, move |loaded| {
        let _ = proxy.send_event(UserEvent::HistoryLoaded {
            history: Box::new(loaded.history),
            stats: Box::new(loaded.stats),
            warnings: loaded.warnings,
        });
    })
}

/// Reads config.json and the active theme before the first frame; problems
/// are logged and the defaults fill in.
fn load_settings() -> (Option<Paths>, Settings) {
    let started = Instant::now();
    let paths = Paths::detect();
    let detected = started.elapsed();
    let (settings, warnings) = config::load_startup(paths.as_ref());
    let loaded = started.elapsed();
    for warning in &warnings {
        log::warn!("config: {warning}");
    }
    log::debug!(
        "config: startup load took {loaded:?} (paths {detected:?}, theme {:?})",
        settings.theme.name
    );
    (paths, settings)
}

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    /// Open the window (`--bench [drawing]`: run a bench; `--profile`:
    /// launch that profile).
    Run {
        bench: Option<BenchKind>,
        /// The ones a bench runs with (`--extensions`).
        extensions: ExtensionSet,
        profile: Option<String>,
    },
    /// `--list-profiles`: print the profiles, no window. `--profile` marks
    /// which one would launch.
    ListProfiles { profile: Option<String> },
    /// `--export-settings <path>`: write the settings bundle, no window.
    Export(PathBuf),
    /// `--import-settings <path>`: import a settings bundle, no window.
    Import(PathBuf),
}

/// Parses the arguments (without the program name). `--export-settings`,
/// `--import-settings`, `--list-profiles` and `--bench` exclude each other;
/// `--profile <name>` goes with a normal run, `--bench` or
/// `--list-profiles`, and `--extensions all|none|<key,…>` only with
/// `--bench`. `--bench drawing` and `--bench typing` pick the
/// drawing and typing benches. Other
/// unknown arguments are logged and ignored.
fn parse_args(args: impl Iterator<Item = String>) -> Result<Command, String> {
    let mut bench: Option<BenchKind> = None;
    let mut list = false;
    let mut extensions: Option<ExtensionSet> = None;
    let mut profile: Option<String> = None;
    let mut transfer: Option<Command> = None;
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        let flag = match arg.as_str() {
            "--bench" => {
                let named = match args.peek().map(String::as_str) {
                    Some("drawing") => Some(BenchKind::Drawing),
                    Some("typing") => Some(BenchKind::Typing),
                    Some("files") => Some(BenchKind::Files),
                    Some("session") => Some(BenchKind::Session),
                    Some("perf") => Some(BenchKind::Perf),
                    Some("sql") if cfg!(feature = "sql") => Some(BenchKind::Sql),
                    Some("project") => Some(BenchKind::Project),
                    Some("workspace") => Some(BenchKind::Workspace),
                    Some("ssh") => Some(BenchKind::Ssh),
                    Some("api") => Some(BenchKind::Api),
                    Some("remote") => Some(BenchKind::Remote),
                    Some("extensions") => Some(BenchKind::Extensions),
                    Some("interact") => Some(BenchKind::Interact),
                    Some("scm") => Some(BenchKind::Scm),
                    _ => None,
                };
                if named.is_some() {
                    args.next();
                }
                bench = Some(named.unwrap_or(BenchKind::Throughput));
                continue;
            }
            "--list-profiles" => {
                list = true;
                continue;
            }
            "--extensions" => {
                let Some(keys) = args.next().filter(|k| !k.starts_with("--")) else {
                    return Err("--extensions needs all, none or their keys".to_owned());
                };
                extensions = Some(ExtensionSet::parse(&keys)?);
                continue;
            }
            "--profile" => {
                let Some(name) = args.next().filter(|n| !n.starts_with("--")) else {
                    return Err("--profile needs a profile name".to_owned());
                };
                if profile.replace(name).is_some() {
                    return Err("--profile can only be given once".to_owned());
                }
                continue;
            }
            "--export-settings" | "--import-settings" => arg,
            _ => {
                log::warn!("ignoring unknown argument {arg:?}");
                continue;
            }
        };
        let Some(path) = args.next().filter(|p| !p.starts_with("--")) else {
            return Err(format!("{flag} needs a file path"));
        };
        if transfer.is_some() {
            return Err(
                "--export-settings and --import-settings cannot be used together".to_owned(),
            );
        }
        let path = PathBuf::from(path);
        transfer = Some(if flag == "--export-settings" {
            Command::Export(path)
        } else {
            Command::Import(path)
        });
    }
    // Outside a bench, `config.json` says which ones are on.
    if extensions.is_some() && bench.is_none() {
        return Err("--extensions only goes with --bench".to_owned());
    }
    let extensions = extensions.unwrap_or_else(ExtensionSet::all);
    match transfer {
        Some(_) if bench.is_some() => {
            Err("--bench cannot be combined with --export-settings or --import-settings".to_owned())
        }
        Some(_) if list => Err(
            "--list-profiles cannot be combined with --export-settings or --import-settings"
                .to_owned(),
        ),
        Some(_) if profile.is_some() => Err(
            "--profile cannot be combined with --export-settings or --import-settings".to_owned(),
        ),
        Some(command) => Ok(command),
        None if list && bench.is_some() => {
            Err("--list-profiles cannot be combined with --bench".to_owned())
        }
        None if list => Ok(Command::ListProfiles { profile }),
        None => Ok(Command::Run {
            bench,
            extensions,
            profile,
        }),
    }
}

/// `--list-profiles`: one line per profile with its command, effective
/// integration and `(default)` on the one that would launch. Detects WSL
/// too, so it can take up to the `wsl.exe` timeout.
fn list_profiles(requested: Option<&str>) {
    let (_, settings) = load_settings();
    let mut warnings = Vec::new();
    let ssh_on = settings
        .config
        .extensions
        .on()
        .contains(extensions::ExtensionId::Ssh);
    let config = &settings.config;
    let launched = shell::profiles::resolve_startup(requested, config, ssh_on, &mut warnings);
    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    let profiles = shell::profiles::list_all(&settings.config);
    print!("{}", profile_table(&profiles, &launched.name));
}

/// The `--list-profiles` text: aligned name, integration and command
/// columns.
fn profile_table(profiles: &[shell::profiles::Profile], launched: &str) -> String {
    let width = profiles
        .iter()
        .map(|p| p.name.chars().count())
        .max()
        .unwrap_or(0);
    let mut text = String::new();
    for profile in profiles {
        let integration = if profile.integrates() { "auto" } else { "off" };
        let default = if profile.name.eq_ignore_ascii_case(launched) {
            "  (default)"
        } else {
            ""
        };
        let ssh = if profile.ssh.is_some() { "  (ssh)" } else { "" };
        text.push_str(&format!(
            "{:width$}  {integration:4}  {}{ssh}{default}\n",
            profile.name,
            profile.command_line(),
        ));
    }
    text
}

/// Runs a settings transfer without a window: the result goes to stdout,
/// errors to stderr. Returns the exit code (0 or 1).
fn run_cli(op: impl FnOnce(&Paths) -> Result<(), String>) -> i32 {
    attach_parent_console();
    let Some(paths) = Paths::detect() else {
        eprintln!("xlr8: cannot determine the configuration directory");
        return 1;
    };
    match op(&paths) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("xlr8: {err}");
            1
        }
    }
}

fn export_settings(paths: &Paths, out: &Path) -> Result<(), String> {
    let report = config::transfer::export(paths, out, config::transfer::ExportOptions::ALL)
        .map_err(|err| err.to_string())?;
    for skipped in &report.skipped {
        eprintln!("warning: skipped {skipped}");
    }
    let mut extras = String::new();
    if report.history {
        extras.push_str(", history");
    }
    if report.stats {
        extras.push_str(", statistics");
    }
    println!(
        "Exported settings, {} theme(s){extras} to {}",
        report.themes,
        report.path.display()
    );
    Ok(())
}

fn import_settings(paths: &Paths, src: &Path) -> Result<(), String> {
    let report = config::transfer::import(paths, src).map_err(|err| err.to_string())?;
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    println!("Imported settings from {}", src.display());
    for path in &report.written {
        println!("  wrote {}", path.display());
    }
    for path in &report.backups {
        println!("  backup {}", path.display());
    }
    Ok(())
}

/// The release binary is a GUI app without a console: attach to the console
/// of the shell that launched it so the CLI output shows there. Without a
/// parent console (launched from Explorer) this does nothing.
fn attach_parent_console() {
    #[cfg(windows)]
    // SAFETY: AttachConsole takes a process id and only changes this
    // process's console; failure (no parent console, or one already
    // attached in debug builds) is harmless.
    unsafe {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> impl Iterator<Item = String> {
        list.iter()
            .map(|a| (*a).to_owned())
            .collect::<Vec<_>>()
            .into_iter()
    }

    #[test]
    fn bench_flag_is_detected() {
        let run = |bench| {
            Ok(Command::Run {
                bench,
                extensions: ExtensionSet::all(),
                profile: None,
            })
        };
        assert_eq!(
            parse_args(args(&["--bench"])),
            run(Some(BenchKind::Throughput))
        );
        assert_eq!(
            parse_args(args(&["--foo", "--bench"])),
            run(Some(BenchKind::Throughput))
        );
        assert_eq!(parse_args(args(&[])), run(None));
        assert_eq!(parse_args(args(&["bench"])), run(None));
        assert_eq!(
            parse_args(args(&["--bench", "drawing"])),
            run(Some(BenchKind::Drawing))
        );
        assert_eq!(
            parse_args(args(&["--bench", "files"])),
            run(Some(BenchKind::Files))
        );
        assert_eq!(
            parse_args(args(&["--bench", "typing"])),
            run(Some(BenchKind::Typing))
        );
        assert_eq!(
            parse_args(args(&["--bench", "perf"])),
            run(Some(BenchKind::Perf))
        );
        assert_eq!(
            parse_args(args(&["--bench", "interact"])),
            run(Some(BenchKind::Interact))
        );
        assert_eq!(
            parse_args(args(&["--bench", "scm"])),
            run(Some(BenchKind::Scm))
        );
        // Only right after `--bench`.
        assert_eq!(
            parse_args(args(&["drawing", "--bench"])),
            run(Some(BenchKind::Throughput))
        );
    }

    #[test]
    fn extensions_flag_goes_with_a_bench() {
        use crate::extensions::ExtensionId;
        let set = |list: &[&str]| match parse_args(args(list)) {
            Ok(Command::Run { extensions, .. }) => Ok(extensions),
            other => Err(format!("{other:?}")),
        };
        let two = [ExtensionId::Api, ExtensionId::Ssh].into_iter().collect();
        assert_eq!(
            set(&["--bench", "perf", "--extensions", "api,ssh"]),
            Ok(two)
        );
        assert_eq!(
            set(&["--extensions", "none", "--bench"]),
            Ok(ExtensionSet::default())
        );
        let all = set(&["--bench", "typing", "--extensions", "all"]);
        assert_eq!(all, Ok(ExtensionSet::all()));
        for wrong in [
            &["--extensions", "all"][..],
            &["--bench", "--extensions"],
            &["--bench", "--extensions", "api,nothing"],
            &["--bench", "--extensions", ""],
        ] {
            assert!(set(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn transfer_flags_take_a_path() {
        assert_eq!(
            parse_args(args(&["--export-settings", r"C:\tmp\s.json"])),
            Ok(Command::Export(PathBuf::from(r"C:\tmp\s.json")))
        );
        assert_eq!(
            parse_args(args(&["--import-settings", "s.json"])),
            Ok(Command::Import(PathBuf::from("s.json")))
        );
        assert!(parse_args(args(&["--export-settings"])).is_err());
        assert!(parse_args(args(&["--import-settings", "--bench"])).is_err());
    }

    #[test]
    fn profile_flag_takes_a_name() {
        let run = |bench, name: &str| {
            Ok(Command::Run {
                bench,
                extensions: ExtensionSet::all(),
                profile: Some(name.to_owned()),
            })
        };
        assert_eq!(
            parse_args(args(&["--profile", "Command Prompt"])),
            run(None, "Command Prompt")
        );
        assert_eq!(
            parse_args(args(&["--bench", "--profile", "Git Bash"])),
            run(Some(BenchKind::Throughput), "Git Bash")
        );
        assert!(parse_args(args(&["--profile"])).is_err());
        assert!(parse_args(args(&["--profile", "--bench"])).is_err());
        assert!(parse_args(args(&["--profile", "a", "--profile", "b"])).is_err());
        assert!(parse_args(args(&["--profile", "a", "--export-settings", "x"])).is_err());
    }

    #[test]
    fn list_profiles_flag() {
        assert_eq!(
            parse_args(args(&["--list-profiles"])),
            Ok(Command::ListProfiles { profile: None })
        );
        assert_eq!(
            parse_args(args(&["--profile", "zsh", "--list-profiles"])),
            Ok(Command::ListProfiles {
                profile: Some("zsh".to_owned())
            })
        );
        assert!(parse_args(args(&["--list-profiles", "--bench"])).is_err());
        assert!(parse_args(args(&["--list-profiles", "--export-settings", "a"])).is_err());
        assert!(parse_args(args(&["--import-settings", "a", "--list-profiles"])).is_err());
    }

    #[test]
    fn profile_table_marks_the_default() {
        use shell::profiles::Profile;
        let mut wsl = Profile::detected("WSL: Ubuntu", PathBuf::from("wsl.exe"));
        wsl.args = vec!["-d".to_owned(), "Ubuntu".to_owned()];
        let profiles = [
            Profile::detected("PowerShell", PathBuf::from("pwsh.exe")),
            Profile::detected("Command Prompt", PathBuf::from("cmd.exe")),
            wsl,
        ];
        assert_eq!(
            profile_table(&profiles, "powershell"),
            "PowerShell      auto  pwsh.exe  (default)\n\
             Command Prompt  off   cmd.exe\n\
             WSL: Ubuntu     off   wsl.exe -d Ubuntu\n"
        );
    }

    #[test]
    fn transfer_flags_exclude_each_other_and_bench() {
        assert!(parse_args(args(&["--export-settings", "a", "--import-settings", "b"])).is_err());
        assert!(parse_args(args(&["--bench", "--export-settings", "a"])).is_err());
        assert!(parse_args(args(&["--import-settings", "a", "--bench"])).is_err());
    }
}
