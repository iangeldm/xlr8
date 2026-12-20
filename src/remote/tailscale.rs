//! Tailscale Serve (SPEC 29): finds the CLI, reads the node's state and
//! creates or removes the one HTTPS route xlr8 owns. Blocking; only the
//! `remote-ts` thread calls it.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotInstalled,
    NotLoggedIn,
    /// HTTPS certificates or MagicDNS are off; with the link to turn them on.
    HttpsDisabled(Option<String>),
    /// Linux: the user is not a Tailscale operator.
    Permission,
    /// The HTTPS port already serves something else.
    PortTaken(u16),
    /// The port is published to the internet.
    Funnel(u16),
    Timeout,
    Failed(String),
}

impl Error {
    /// What went wrong and what to do about it.
    pub fn message(&self) -> String {
        match self {
            Self::NotInstalled => {
                "Tailscale is not installed. Get it at tailscale.com/download".to_owned()
            }
            Self::NotLoggedIn => "Tailscale is not connected. Sign in and try again".to_owned(),
            Self::HttpsDisabled(Some(url)) => {
                format!("Enable HTTPS and MagicDNS for your tailnet: {url}")
            }
            Self::HttpsDisabled(None) => {
                "Enable MagicDNS and HTTPS certificates in the Tailscale admin console".to_owned()
            }
            Self::Permission => {
                "Tailscale refused. Run: sudo tailscale set --operator=$USER".to_owned()
            }
            Self::PortTaken(port) => {
                format!("HTTPS port {port} already serves something else. Change remote.https_port")
            }
            Self::Funnel(port) => format!(
                "Port {port} is public through Tailscale Funnel. Turn Funnel off or change \
                 remote.https_port"
            ),
            Self::Timeout => "Tailscale did not answer in 15 seconds".to_owned(),
            Self::Failed(why) => format!("Tailscale: {why}"),
        }
    }
}

/// What a finished command said.
#[derive(Debug, Clone, Default)]
pub struct Output {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs the CLI; faked in tests.
pub trait Cli {
    fn run(&self, args: &[&str]) -> Result<Output, Error>;
}

/// The installed `tailscale`.
pub struct Installed(PathBuf);

impl Installed {
    pub fn find() -> Result<Self, Error> {
        let name = if cfg!(windows) {
            "tailscale.exe"
        } else {
            "tailscale"
        };
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut candidates: Vec<PathBuf> =
            std::env::split_paths(&path).map(|d| d.join(name)).collect();
        if cfg!(windows) {
            if let Some(dir) = std::env::var_os("ProgramFiles") {
                candidates.push(PathBuf::from(dir).join("Tailscale").join(name));
            }
        } else if cfg!(target_os = "macos") {
            candidates.extend(
                [
                    "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
                    "/usr/local/bin/tailscale",
                    "/opt/homebrew/bin/tailscale",
                ]
                .map(PathBuf::from),
            );
        }
        candidates
            .into_iter()
            .find(|p| p.is_file())
            .map(Self)
            .ok_or(Error::NotInstalled)
    }
}

impl Cli for Installed {
    fn run(&self, args: &[&str]) -> Result<Output, Error> {
        run_with_timeout(&self.0, args, TIMEOUT)
    }
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(mut pipe) = pipe {
        let _ = thread::Builder::new()
            .name("remote-ts".into())
            .spawn(move || {
                let mut chunk = [0u8; 4096];
                while let Ok(n @ 1..) = pipe.read(&mut chunk) {
                    if tx.send(chunk[..n].to_vec()).is_err() {
                        break;
                    }
                }
            });
    }
    rx
}

fn run_with_timeout(program: &PathBuf, args: &[&str], limit: Duration) -> Result<Output, Error> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console flashes behind xlr8.
        command.creation_flags(0x0800_0000);
    }
    let mut child = command.spawn().map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => Error::NotInstalled,
        std::io::ErrorKind::PermissionDenied => Error::Permission,
        _ => Error::Failed(err.to_string()),
    })?;
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let until = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(20)),
            _ => break None,
        }
    };
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    // Bounded: a grandchild may keep a pipe open.
    let collect = |rx: std::sync::mpsc::Receiver<Vec<u8>>| {
        let mut bytes = Vec::new();
        while let Ok(chunk) = rx.recv_timeout(Duration::from_millis(500)) {
            bytes.extend(chunk);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    };
    let (stdout, stderr) = (collect(out), collect(err));
    match status {
        Some(status) => Ok(Output {
            success: status.success(),
            stdout,
            stderr,
        }),
        // Without HTTPS, `serve` prints where to enable it and waits.
        None => Err(admin_link(&format!("{stdout}\n{stderr}"))
            .map_or(Error::Timeout, |url| Error::HttpsDisabled(Some(url)))),
    }
}

fn admin_link(text: &str) -> Option<String> {
    text.split_whitespace()
        .find(|w| w.starts_with("https://login.tailscale.com/"))
        .map(str::to_owned)
}

/// A failed command's cause.
fn failure(output: &Output) -> Error {
    let text = format!("{}\n{}", output.stdout, output.stderr);
    let lower = text.to_lowercase();
    if let Some(url) = admin_link(&text) {
        Error::HttpsDisabled(Some(url))
    } else if lower.contains("access denied") || lower.contains("--operator") {
        Error::Permission
    } else if lower.contains("logged out") || lower.contains("not logged in") {
        Error::NotLoggedIn
    } else {
        let line = text.lines().map(str::trim).find(|l| !l.is_empty());
        Error::Failed(line.unwrap_or("the command failed").to_owned())
    }
}

fn json(cli: &dyn Cli, args: &[&str]) -> Result<Value, Error> {
    let output = cli.run(args)?;
    if !output.success {
        return Err(failure(&output));
    }
    let text = output.stdout.trim();
    if text.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    serde_json::from_str(text).map_err(|err| Error::Failed(format!("unexpected output: {err}")))
}

/// This PC's name in the tailnet, once it can serve HTTPS.
pub fn node_name(cli: &dyn Cli) -> Result<String, Error> {
    let status = json(cli, &["status", "--json"])?;
    if status["BackendState"].as_str() != Some("Running") {
        return Err(Error::NotLoggedIn);
    }
    let magic_dns = status["CurrentTailnet"]["MagicDNSEnabled"].as_bool();
    let certificates = status["CertDomains"]
        .as_array()
        .is_some_and(|d| !d.is_empty());
    let name = status["Self"]["DNSName"]
        .as_str()
        .map(|n| n.trim_end_matches('.'))
        .unwrap_or_default();
    if magic_dns == Some(false) || !certificates || name.is_empty() {
        return Err(Error::HttpsDisabled(None));
    }
    Ok(name.to_owned())
}

/// What the HTTPS port serves now.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    Free,
    /// Already proxying to our local port.
    Ours,
    Taken,
    Funnel,
}

fn proxy_of(local_port: u16) -> String {
    format!("http://127.0.0.1:{local_port}")
}

/// Reads `serve status --json` for one port.
pub fn route_state(config: &Value, https_port: u16, local_port: u16) -> Route {
    let suffix = format!(":{https_port}");
    let on_port = |map: &Value| -> Vec<Value> {
        map.as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| k.ends_with(&suffix))
            .map(|(_, v)| v.clone())
            .collect()
    };
    // Foreground sessions nest the same shape.
    let nested = config["Foreground"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, v)| v);
    let mut ours = false;
    let mut taken = false;
    for serve in std::iter::once(config).chain(nested) {
        if on_port(&serve["AllowFunnel"])
            .iter()
            .any(|v| v.as_bool() == Some(true))
        {
            return Route::Funnel;
        }
        for web in on_port(&serve["Web"]) {
            let handlers = web["Handlers"].as_object();
            let only_ours = handlers.is_some_and(|h| {
                h.len() == 1
                    && h.get("/")
                        .is_some_and(|r| r["Proxy"].as_str() == Some(&proxy_of(local_port)))
            });
            if only_ours {
                ours = true;
            } else {
                taken = true;
            }
        }
        if serve["TCP"][https_port.to_string()]["TCPForward"].is_string() {
            taken = true;
        }
    }
    if taken {
        Route::Taken
    } else if ours {
        Route::Ours
    } else {
        Route::Free
    }
}

/// The command shown to the user before it runs.
pub fn serve_command(https_port: u16, local_port: u16) -> String {
    format!(
        "tailscale serve --bg --https={https_port} {}",
        proxy_of(local_port)
    )
}

/// Makes the route exist, without touching anybody else's. Returns
/// `name:port`.
pub fn enable(cli: &dyn Cli, https_port: u16, local_port: u16) -> Result<String, Error> {
    let name = node_name(cli)?;
    let config = json(cli, &["serve", "status", "--json"])?;
    match route_state(&config, https_port, local_port) {
        Route::Funnel => return Err(Error::Funnel(https_port)),
        Route::Taken => return Err(Error::PortTaken(https_port)),
        Route::Ours => {}
        Route::Free => {
            let output = cli.run(&[
                "serve",
                "--bg",
                &format!("--https={https_port}"),
                &proxy_of(local_port),
            ])?;
            if !output.success {
                return Err(failure(&output));
            }
        }
    }
    Ok(format!("{name}:{https_port}"))
}

/// Removes the route on `https_port` if it is still ours.
pub fn disable(cli: &dyn Cli, https_port: u16, local_port: u16) -> Result<(), Error> {
    let config = json(cli, &["serve", "status", "--json"])?;
    if route_state(&config, https_port, local_port) != Route::Ours {
        return Ok(());
    }
    let output = cli.run(&["serve", &format!("--https={https_port}"), "off"])?;
    if output.success {
        Ok(())
    } else {
        Err(failure(&output))
    }
}

/// What a shared port proxies to; `localhost` reaches a server that only
/// listens on `::1`.
fn backend(port: u16, ipv6: bool) -> String {
    if ipv6 {
        format!("http://localhost:{port}")
    } else {
        proxy_of(port)
    }
}

/// Whether the route on `port` is free, or a share of ours, for `ipv6`.
fn share_state(config: &Value, port: u16, ipv6: bool) -> Route {
    // `route_state` knows `127.0.0.1`: say the other form the same way.
    let mut text = config.to_string();
    if ipv6 {
        text = text.replace(&backend(port, true), &proxy_of(port));
    }
    let config = serde_json::from_str(&text).unwrap_or(Value::Null);
    route_state(&config, port, port)
}

/// Serves the local `port` on the same HTTPS port of the tailnet (SPEC 33),
/// without touching anybody's route and never through Funnel.
pub fn share(cli: &dyn Cli, port: u16, ipv6: bool) -> Result<(), Error> {
    let config = json(cli, &["serve", "status", "--json"])?;
    match share_state(&config, port, ipv6) {
        Route::Funnel => Err(Error::Funnel(port)),
        Route::Taken => Err(Error::Failed(format!(
            "HTTPS port {port} already serves something else"
        ))),
        Route::Ours => Ok(()),
        Route::Free => {
            let output = cli.run(&[
                "serve",
                "--bg",
                &format!("--https={port}"),
                &backend(port, ipv6),
            ])?;
            if output.success {
                Ok(())
            } else {
                Err(failure(&output))
            }
        }
    }
}

/// Removes a share of `port`, if the route is still ours.
pub fn unshare(cli: &dyn Cli, port: u16) -> Result<(), Error> {
    let config = json(cli, &["serve", "status", "--json"])?;
    let ours = [false, true]
        .into_iter()
        .any(|ipv6| share_state(&config, port, ipv6) == Route::Ours);
    if !ours {
        return Ok(());
    }
    let output = cli.run(&["serve", &format!("--https={port}"), "off"])?;
    if output.success {
        Ok(())
    } else {
        Err(failure(&output))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    const STATUS: &str = r#"{"BackendState":"Running","CertDomains":["pc.tail.ts.net"],
        "CurrentTailnet":{"MagicDNSEnabled":true},"Self":{"DNSName":"pc.tail.ts.net."}}"#;

    /// Answers by the first argument that matters; records what ran.
    struct Fake {
        status: &'static str,
        serve: String,
        change: Result<Output, Error>,
        ran: RefCell<Vec<String>>,
    }

    #[test]
    fn a_share_never_takes_a_route_and_only_removes_its_own() {
        let free = fake("{}");
        share(&free, 3000, false).unwrap();
        assert!(
            free.ran
                .borrow()
                .iter()
                .any(|c| c.contains("--https=3000 http://127.0.0.1:3000"))
        );
        let other =
            fake(r#"{"Web":{"pc:3000":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:9"}}}}}"#);
        assert!(share(&other, 3000, false).is_err());
        unshare(&other, 3000).unwrap();
        assert!(!other.ran.borrow().iter().any(|c| c.ends_with("off")));
        let ours =
            fake(r#"{"Web":{"pc:3000":{"Handlers":{"/":{"Proxy":"http://localhost:3000"}}}}}"#);
        unshare(&ours, 3000).unwrap();
        assert!(ours.ran.borrow().iter().any(|c| c.ends_with("off")));
    }

    fn fake(serve: &str) -> Fake {
        Fake {
            status: STATUS,
            serve: serve.to_owned(),
            change: Ok(Output {
                success: true,
                ..Output::default()
            }),
            ran: RefCell::default(),
        }
    }

    impl Cli for Fake {
        fn run(&self, args: &[&str]) -> Result<Output, Error> {
            self.ran.borrow_mut().push(args.join(" "));
            let ok = |stdout: &str| {
                Ok(Output {
                    success: true,
                    stdout: stdout.to_owned(),
                    stderr: String::new(),
                })
            };
            match args {
                ["status", ..] => ok(self.status),
                ["serve", "status", ..] => ok(&self.serve),
                _ => self.change.clone(),
            }
        }
    }

    fn web(port: u16, proxy: &str) -> String {
        format!(
            r#"{{"Web":{{"pc.tail.ts.net:{port}":{{"Handlers":{{"/":{{"Proxy":"{proxy}"}}}}}}}}}}"#
        )
    }

    #[test]
    fn creates_the_route_on_a_free_port_only() {
        let cli = fake("{}");
        assert_eq!(enable(&cli, 8443, 47710), Ok("pc.tail.ts.net:8443".into()));
        assert_eq!(
            cli.ran.borrow().last().unwrap(),
            "serve --bg --https=8443 http://127.0.0.1:47710"
        );
        let cli = fake(&web(8443, "http://127.0.0.1:47710"));
        assert!(enable(&cli, 8443, 47710).is_ok());
        assert_eq!(cli.ran.borrow().len(), 2, "nothing to change");
        let cli = fake(&web(8443, "http://127.0.0.1:3000"));
        assert_eq!(enable(&cli, 8443, 47710), Err(Error::PortTaken(8443)));
        assert_eq!(cli.ran.borrow().len(), 2);
    }

    #[test]
    fn funnel_is_refused() {
        let cli = fake(r#"{"AllowFunnel":{"pc.tail.ts.net:8443":true}}"#);
        assert_eq!(enable(&cli, 8443, 47710), Err(Error::Funnel(8443)));
    }

    #[test]
    fn disable_removes_only_our_route() {
        let cli = fake(&web(8443, "http://127.0.0.1:47710"));
        disable(&cli, 8443, 47710).unwrap();
        assert_eq!(cli.ran.borrow().last().unwrap(), "serve --https=8443 off");
        let cli = fake(&web(8443, "http://127.0.0.1:3000"));
        disable(&cli, 8443, 47710).unwrap();
        assert_eq!(cli.ran.borrow().len(), 1);
    }

    #[test]
    fn states_with_a_solution() {
        let mut cli = fake("{}");
        cli.status = r#"{"BackendState":"NeedsLogin"}"#;
        assert_eq!(enable(&cli, 8443, 47710), Err(Error::NotLoggedIn));
        cli.status = r#"{"BackendState":"Running","Self":{"DNSName":"pc."}}"#;
        assert_eq!(enable(&cli, 8443, 47710), Err(Error::HttpsDisabled(None)));

        let mut cli = fake("{}");
        cli.change = Ok(Output {
            success: false,
            stderr: "Access denied: serve config denied".into(),
            ..Output::default()
        });
        assert_eq!(enable(&cli, 8443, 47710), Err(Error::Permission));
        cli.change = Ok(Output {
            success: false,
            stdout: "Serve is not enabled. Visit https://login.tailscale.com/f/serve?node=x".into(),
            ..Output::default()
        });
        assert_eq!(
            enable(&cli, 8443, 47710),
            Err(Error::HttpsDisabled(Some(
                "https://login.tailscale.com/f/serve?node=x".into()
            )))
        );
    }

    #[test]
    fn a_command_that_hangs_times_out() {
        let (program, args): (&str, &[&str]) = if cfg!(windows) {
            (
                "C:\\Windows\\System32\\ping.exe",
                &["-n", "30", "127.0.0.1"],
            )
        } else {
            ("/bin/sleep", &["30"])
        };
        let started = Instant::now();
        let result = run_with_timeout(&PathBuf::from(program), args, Duration::from_millis(100));
        assert_eq!(result.err(), Some(Error::Timeout));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
