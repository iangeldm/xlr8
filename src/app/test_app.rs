//! A real [`App`] for the tests, without a window: its own folders, its
//! events and its timers. The event loop can only be made once in a process,
//! so every test shares it, one at a time.

use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::WindowId;

use super::App;
use crate::app_state::AppState;
use crate::config::paths::Paths;
use crate::event::UserEvent;
use crate::extensions::ExtensionId;
use crate::extensions::migrate::{Startup, Step};
use crate::shell::profiles::Profile;
use crate::ui::settings::worker::SettingsWorker;

/// How often the loop looks for the next job of a test.
const POLL: Duration = Duration::from_millis(5);

type Job = Box<dyn FnOnce(&mut Host, &ActiveEventLoop) + Send>;

type Panic = Box<dyn std::any::Any + Send>;

struct Host {
    app: Option<App>,
    /// The app panicked outside a job: the next one hands it to its test.
    panicked: Option<Panic>,
    jobs: Receiver<Job>,
    /// When the app asked to be woken up.
    deadline: Option<Instant>,
    /// How many apps it has had.
    apps: usize,
}

impl Host {
    fn with_app(&mut self, work: impl FnOnce(&mut App)) {
        if let Some(app) = &mut self.app
            && let Err(panic) = catch_unwind(AssertUnwindSafe(|| work(app)))
        {
            self.panicked = Some(panic);
        }
    }
}

impl ApplicationHandler<UserEvent> for Host {
    fn resumed(&mut self, _: &ActiveEventLoop) {}

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        self.with_app(|app| app.user_event(event_loop, event));
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        while let Ok(job) = self.jobs.try_recv() {
            job(self, event_loop);
        }
        self.with_app(|app| app.about_to_wait(event_loop));
        if self.app.is_some() {
            self.deadline = match event_loop.control_flow() {
                ControlFlow::WaitUntil(at) => Some(at),
                _ => None,
            };
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + POLL));
    }
}

struct Loop {
    jobs: Mutex<Sender<Job>>,
    proxy: Mutex<EventLoopProxy<UserEvent>>,
}

/// The loop of every test; `None` where it cannot run (macOS wants the main
/// thread; Linux, a display).
fn event_loop() -> Option<&'static Loop> {
    static LOOP: OnceLock<Option<Loop>> = OnceLock::new();
    LOOP.get_or_init(|| {
        if cfg!(target_os = "macos") {
            return None;
        }
        let (jobs, received) = channel();
        let (started, start) = channel();
        std::thread::Builder::new()
            .name("test-app".to_owned())
            .spawn(move || {
                let mut builder = EventLoop::<UserEvent>::with_user_event();
                #[cfg(windows)]
                {
                    use winit::platform::windows::EventLoopBuilderExtWindows;
                    builder.with_any_thread(true);
                }
                #[cfg(target_os = "linux")]
                {
                    use winit::platform::wayland::EventLoopBuilderExtWayland;
                    use winit::platform::x11::EventLoopBuilderExtX11;
                    EventLoopBuilderExtWayland::with_any_thread(&mut builder, true);
                    EventLoopBuilderExtX11::with_any_thread(&mut builder, true);
                }
                let Ok(event_loop) = builder.build() else {
                    return;
                };
                let _ = started.send(event_loop.create_proxy());
                let mut host = Host {
                    app: None,
                    panicked: None,
                    jobs: received,
                    deadline: None,
                    apps: 0,
                };
                let _ = event_loop.run_app(&mut host);
            })
            .ok()?;
        let proxy = start.recv().ok()?;
        Some(Loop {
            jobs: Mutex::new(jobs),
            proxy: Mutex::new(proxy),
        })
    })
    .as_ref()
}

pub(super) struct TestApp {
    event_loop: &'static Loop,
    pub dir: PathBuf,
    _turn: MutexGuard<'static, ()>,
}

impl TestApp {
    /// An app with the extensions of `on`, `config` as its `config.json` and
    /// a terminal. `None` where there is no event loop.
    pub fn start(on: &[ExtensionId], config: serde_json::Value) -> Option<Self> {
        static TURN: Mutex<()> = Mutex::new(());
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(event_loop) = event_loop() else {
            eprintln!("skipped: no event loop here");
            return None;
        };
        let dir = std::env::temp_dir().join(format!(
            "xlr8-app-{}-{:x}",
            std::process::id(),
            crate::api::model::random_u64()
        ));
        let test = Self {
            event_loop,
            dir,
            _turn: turn,
        };
        for folder in ["config", "data", "home"] {
            std::fs::create_dir_all(test.dir.join(folder)).expect("folders");
        }
        test.write_config(config, on);
        test.open(on);
        Some(test)
    }

    pub fn paths(&self) -> Paths {
        Paths {
            config_dir: self.dir.join("config"),
            data_dir: self.dir.join("data"),
        }
    }

    pub fn write_config(&self, mut config: serde_json::Value, on: &[ExtensionId]) {
        let section = on.iter().map(|id| (id.spec().key.to_owned(), true.into()));
        config["extensions"] = serde_json::Value::Object(section.collect());
        let text = serde_json::to_string_pretty(&config).expect("json");
        std::fs::write(self.paths().config_file(), text).expect("config.json");
    }

    /// Starts the app on its folders.
    fn open(&self, on: &[ExtensionId]) {
        let (paths, home) = (self.paths(), self.dir.join("home"));
        let on = on.iter().copied().collect();
        let proxy = self.event_loop.proxy.lock().expect("proxy").clone();
        self.job(move |host, _| {
            let (settings, _) = crate::config::load_startup(Some(&paths));
            let sink = proxy.clone();
            let worker = SettingsWorker::spawn(paths.clone(), move |e| sink.send_event(e).is_ok());
            let mut app = App::new(
                proxy,
                None,
                settings,
                None,
                Some(paths.data_dir.clone()),
                Some(paths.themes_dir()),
                None,
                worker,
                AppState {
                    welcome_seen: true,
                    extensions_migrated: true,
                    ..AppState::load(&paths.state_file())
                },
                Some(paths.state_file()),
                None,
                (None, None),
                Startup {
                    on,
                    step: Step::Settled,
                },
                Some(paths),
            );
            app.home_dir = Some(home);
            // The end of a shell of the app before this one may arrive now:
            // its tab must not be one of these.
            for _ in 0..host.apps * 100 {
                app.tabs.allocate_id();
            }
            host.apps += 1;
            app.spawn_tab(shell());
            host.app = Some(app);
        });
        self.until("the terminal", |app| !app.tabs.is_empty());
    }

    /// Closes the app and starts it again on the same folders.
    pub fn restart(&self, on: &[ExtensionId]) {
        self.close();
        self.open(on);
    }

    /// Closes the app.
    fn close(&self) {
        let closed = catch_unwind(AssertUnwindSafe(|| {
            self.job(|host, event_loop| {
                if let Some(mut app) = host.app.take() {
                    // The end of this process would leave them running.
                    for tab in app.tabs.tabs_mut() {
                        tab.session.kill();
                    }
                    app.exiting(event_loop);
                }
            });
        }));
        // Two panics at once would end the process without a word.
        if let Err(panic) = closed
            && !std::thread::panicking()
        {
            resume_unwind(panic);
        }
    }

    /// Runs `work` in the loop.
    pub fn run<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut App, &ActiveEventLoop) -> R + Send + 'static,
    ) -> R {
        self.job(move |host, event_loop| work(host.app.as_mut().expect("an app"), event_loop))
    }

    /// Waits until `done`. The limit only ends a test that hangs: a busy
    /// machine takes seconds to start git.
    pub fn until(&self, what: &str, done: impl Fn(&mut App) -> bool + Send + Sync + 'static) {
        let done = std::sync::Arc::new(done);
        let limit = Instant::now() + Duration::from_secs(20);
        loop {
            let check = std::sync::Arc::clone(&done);
            if self.run(move |app, _| check(app)) {
                return;
            }
            assert!(Instant::now() < limit, "waited too long for {what}");
            std::thread::sleep(POLL);
        }
    }

    /// `config.json` changed to `config` with `on`, from outside.
    pub fn reload(&self, config: serde_json::Value, on: &[ExtensionId]) {
        self.write_config(config, on);
        let paths = self.paths();
        self.run(move |app, event_loop| {
            let (settings, warnings) = crate::config::load(&paths).expect("config");
            let event = UserEvent::SettingsReloaded {
                settings: Box::new(settings),
                warnings,
                changed_at: Instant::now(),
            };
            app.user_event(event_loop, event);
        });
    }

    fn job<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Host, &ActiveEventLoop) -> R + Send + 'static,
    ) -> R {
        let (done, answer) = channel();
        let job: Job = Box::new(move |host, event_loop| {
            let result = match host.panicked.take() {
                Some(panic) => Err(panic),
                None => catch_unwind(AssertUnwindSafe(|| work(host, event_loop))),
            };
            let _ = done.send(result);
        });
        let jobs = &self.event_loop.jobs;
        let sent = jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(job);
        sent.expect("the loop runs");
        match answer.recv().expect("the loop runs") {
            Ok(result) => result,
            Err(panic) => resume_unwind(panic),
        }
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        self.close();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A shell that every machine has.
fn shell() -> Profile {
    if cfg!(windows) {
        Profile::detected("Test", "cmd.exe".into())
    } else {
        Profile::detected("Test", "/bin/sh".into())
    }
}
