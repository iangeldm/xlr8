//! «Test Connection» of the SSH page (SPEC 36): a non-interactive `ssh`
//! that runs `exit`, on the `ssh-test` thread.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{NO_PROGRAM, SshTarget, command};
use crate::extensions::{ExtensionId, threads};
use crate::scm::exec::{collect, drain};

/// `ssh` is killed after this.
const TIMEOUT: Duration = Duration::from_secs(10);

/// The result of `ssh`'s exit and error output, as the page shows it.
pub fn result(success: bool, stderr: &str) -> String {
    if success {
        return "Connected".to_owned();
    }
    if stderr.contains("Permission denied") {
        return "Reachable, needs a password or passphrase".to_owned();
    }
    stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("ssh failed")
        .to_owned()
}

fn arguments(target: &SshTarget) -> Vec<String> {
    let mut args: Vec<String> = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=5"]
        .map(str::to_owned)
        .to_vec();
    // Only who and how: a test sets no forwarding up.
    let connection = SshTarget {
        forwards: Vec::new(),
        ..target.clone()
    };
    args.extend(command::options(&connection));
    args.push(target.host.clone());
    args.push("exit".to_owned());
    args
}

/// Runs the test. Blocks for up to 10 s: never call it on the UI thread.
pub fn connect(program: Option<&Path>, target: &SshTarget) -> String {
    let Some(program) = program else {
        return NO_PROGRAM.to_owned();
    };
    let mut command = Command::new(program);
    command
        .args(arguments(target))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No console window flashes over the app.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => return format!("Cannot run ssh: {err}"),
    };
    let _held = threads::hold_process(ExtensionId::Ssh, child.id());
    let stderr = child.stderr.take().map(drain);
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                // A connection it shares may outlive it and hold the pipe.
                let stderr = stderr.map(|rx| collect(&rx)).unwrap_or_default();
                return result(status.success(), &String::from_utf8_lossy(&stderr));
            }
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return "No answer in 10 seconds".to_owned();
            }
            Err(err) => return format!("Cannot wait for ssh: {err}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results() {
        assert_eq!(result(true, "Warning: x"), "Connected");
        assert_eq!(
            result(false, "me@h: Permission denied (publickey,password).\r\n"),
            "Reachable, needs a password or passphrase"
        );
        assert_eq!(
            result(
                false,
                "ssh: Could not resolve hostname nope: Name or service not known\r\n\r\n"
            ),
            "ssh: Could not resolve hostname nope: Name or service not known"
        );
        assert_eq!(result(false, ""), "ssh failed");
    }

    #[test]
    fn the_test_is_non_interactive_and_forwards_nothing() {
        let target = SshTarget {
            host: "api".to_owned(),
            port: Some(22),
            forwards: vec![Default::default()],
            ..SshTarget::default()
        };
        assert_eq!(
            arguments(&target),
            [
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=5",
                "-p",
                "22",
                "api",
                "exit"
            ]
        );
    }
}
