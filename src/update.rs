//! Updates (v1.7.1): the latest GitHub release is compared with this build
//! and, when the user asks, downloaded, checked against its SHA-256 and
//! installed by a small script that waits for xlr8 to close.
//!
//! Everything here runs off the event loop. The only request at rest is one
//! every [`EVERY`] to GitHub's public API; `updates.check: false` stops it.

use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use serde_json::Value;

const LATEST: &str = "https://api.github.com/repos/iangeldm/xlr8/releases/latest";
/// Only files of this repository's releases are ever downloaded.
const DOWNLOADS: &str = "https://github.com/iangeldm/xlr8/releases/download/";
const SUMS: &str = "SHA256SUMS.txt";
/// The first check waits for the app to be in use.
const FIRST: Duration = Duration::from_secs(5);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const TIMEOUT: Duration = Duration::from_secs(20);
/// No release file is near this.
const MAX_BYTES: u64 = 500 * 1024 * 1024;

/// How this copy of xlr8 was installed, so how it is replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Install {
    /// Under `Program Files`: the MSI upgrades it.
    Msi,
    /// The Windows zip, unpacked anywhere.
    Portable,
    /// A Linux AppImage: the file itself is replaced.
    AppImage(PathBuf),
    /// Anything else (macOS, a `.deb`, a build from source): the release page.
    Page,
}

impl Install {
    /// The end of the release file's name that fits this install.
    fn suffix(&self) -> Option<&'static str> {
        match self {
            Self::Msi => Some("windows-x86_64.msi"),
            Self::Portable => Some("windows-x86_64.zip"),
            Self::AppImage(_) => Some("linux-x86_64.AppImage"),
            Self::Page => None,
        }
    }
}

/// A release newer than this build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// Without the `v`.
    pub version: String,
    pub page: String,
    /// Name and URL of the file for this install.
    pub asset: Option<(String, String)>,
    pub sums: Option<String>,
}

#[derive(Debug)]
pub enum UpdateEvent {
    Available(Box<Release>),
    /// The answer to [`spawn_check`]: a newer release, or none.
    Checked(Option<Box<Release>>),
    /// Downloaded and verified: starting this replaces xlr8 once it closes.
    Ready(Box<Command>),
    Failed(String),
}

pub fn detect_install(exe: &Path, appimage: Option<PathBuf>) -> Install {
    if let Some(image) = appimage.filter(|_| cfg!(target_os = "linux")) {
        return Install::AppImage(image);
    }
    if !cfg!(windows) {
        return Install::Page;
    }
    let path = exe.to_string_lossy().to_ascii_lowercase();
    if path.contains("\\program files") {
        Install::Msi
    } else if path.contains("\\target\\") {
        // A build from source is not replaced.
        Install::Page
    } else {
        Install::Portable
    }
}

fn this_install() -> Install {
    match std::env::current_exe() {
        Ok(exe) => detect_install(&exe, std::env::var_os("APPIMAGE").map(PathBuf::from)),
        Err(_) => Install::Page,
    }
}

fn numbers(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim_start_matches('v').split('.');
    let mut next = || parts.next()?.parse().ok();
    let out = [next()?, next()?, next()?];
    parts.next().is_none().then_some(out)
}

/// Whether `tag` is a later version than `current`; pre-releases never are.
pub fn is_newer(current: &str, tag: &str) -> bool {
    matches!((numbers(current), numbers(tag)), (Some(a), Some(b)) if b > a)
}

/// GitHub's «latest release» answer, when it is newer than `current`.
pub fn parse_release(json: &str, current: &str, install: &Install) -> Option<Release> {
    let value: Value = serde_json::from_str(json).ok()?;
    let tag = value.get("tag_name")?.as_str()?;
    if !is_newer(current, tag) {
        return None;
    }
    let files: Vec<(&str, &str)> = value
        .get("assets")?
        .as_array()?
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?;
            let url = a.get("browser_download_url")?.as_str()?;
            url.starts_with(DOWNLOADS).then_some((name, url))
        })
        .collect();
    let asset = install.suffix().and_then(|suffix| {
        files
            .iter()
            .find(|(name, _)| name.ends_with(suffix) && !name.contains(['/', '\\']))
            .map(|(name, url)| ((*name).to_owned(), (*url).to_owned()))
    });
    Some(Release {
        version: tag.trim_start_matches('v').to_owned(),
        page: format!("https://github.com/iangeldm/xlr8/releases/tag/{tag}"),
        asset,
        sums: files
            .iter()
            .find(|(name, _)| *name == SUMS)
            .map(|(_, url)| (*url).to_owned()),
    })
}

/// The digest `SHA256SUMS.txt` gives for `name`.
fn expected_digest<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().find_map(|line| {
        let (digest, file) = line.split_once(char::is_whitespace)?;
        (file.trim_start().trim_start_matches('*') == name).then_some(digest)
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(TIMEOUT)
        // A stalled download ends, instead of never answering.
        .timeout_read(TIMEOUT)
        .build();
    let response = agent
        .get(url)
        .set("User-Agent", "xlr8-updater")
        .call()
        .map_err(|e| format!("Cannot reach GitHub: {e}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .take(MAX_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("The download failed: {e}"))?;
    Ok(bytes)
}

/// Looks for a newer release now and then, for as long as the app runs.
pub fn spawn_checker(sink: impl Fn(UpdateEvent) + Send + 'static) {
    let spawned = thread::Builder::new()
        .name("update-check".into())
        .spawn(move || {
            let install = this_install();
            thread::sleep(FIRST);
            loop {
                match get(LATEST) {
                    Ok(body) => {
                        let body = String::from_utf8_lossy(&body);
                        let current = env!("CARGO_PKG_VERSION");
                        if let Some(release) = parse_release(&body, current, &install) {
                            sink(UpdateEvent::Available(Box::new(release)));
                        }
                    }
                    // Offline is normal: only the log hears of it.
                    Err(why) => log::debug!("update check: {why}"),
                }
                thread::sleep(EVERY);
            }
        });
    if let Err(err) = spawned {
        log::warn!("cannot start the update check: {err}");
    }
}

/// Looks for a newer release now, because the user asked.
pub fn spawn_check(sink: impl Fn(UpdateEvent) + Send + 'static) -> bool {
    let spawned = thread::Builder::new()
        .name("update-check-now".into())
        .spawn(move || {
            sink(match get(LATEST) {
                Ok(body) => UpdateEvent::Checked(
                    parse_release(
                        &String::from_utf8_lossy(&body),
                        env!("CARGO_PKG_VERSION"),
                        &this_install(),
                    )
                    .map(Box::new),
                ),
                Err(why) => UpdateEvent::Failed(why),
            });
        });
    if let Err(err) = &spawned {
        log::warn!("cannot start the update check: {err}");
    }
    spawned.is_ok()
}

/// Downloads `release` into `dir` and prepares the script that installs it.
pub fn spawn_download(release: Release, dir: PathBuf, sink: impl Fn(UpdateEvent) + Send + 'static) {
    let spawned =
        thread::Builder::new()
            .name("update-download".into())
            .spawn(move || match download(&release, &dir) {
                Ok(command) => sink(UpdateEvent::Ready(Box::new(command))),
                Err(why) => sink(UpdateEvent::Failed(why)),
            });
    if let Err(err) = spawned {
        log::warn!("cannot start the update download: {err}");
    }
}

fn download(release: &Release, dir: &Path) -> Result<Command, String> {
    let (Some((name, url)), Some(sums)) = (&release.asset, &release.sums) else {
        return Err("This release has no file for this computer".to_owned());
    };
    let sums = get(sums)?;
    let expected = expected_digest(&String::from_utf8_lossy(&sums), name)
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| "The release lists no checksum for its file".to_owned())?;
    let bytes = get(url)?;
    if sha256_hex(&bytes) != expected {
        return Err("The download does not match its checksum; nothing was changed".to_owned());
    }
    let save = |e: io::Error| format!("Cannot save the update: {e}");
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).map_err(save)?;
    let package = dir.join(name);
    std::fs::write(&package, bytes).map_err(save)?;
    let exe = std::env::current_exe().map_err(save)?;
    installer(&this_install(), dir, &package, &exe).map_err(save)
}

/// Waits for xlr8 to end (giving up after ten minutes, when the user kept it
/// open), installs and starts it again. Paths are arguments, never code.
const WINDOWS_SCRIPT: &str = r#"param($AppId, $Kind, $Package, $Exe)
$ErrorActionPreference = 'Stop'
$app = Get-Process -Id $AppId -ErrorAction SilentlyContinue
if ($app -and -not $app.WaitForExit(600000)) { exit 1 }
if ($Kind -eq 'msi') {
    Start-Process msiexec.exe -Wait -ArgumentList '/i', ('"' + $Package + '"'), '/passive', '/norestart'
} else {
    $old = $Exe + '.old'
    Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue
    Rename-Item -LiteralPath $Exe -NewName (Split-Path $old -Leaf)
    try {
        & "$env:SystemRoot\System32\tar.exe" -xf $Package -C (Split-Path $Exe)
        if ($LASTEXITCODE -ne 0) { throw 'cannot unpack' }
    } catch {
        Move-Item -LiteralPath $old -Destination $Exe -Force
    }
}
Start-Process -FilePath $Exe
"#;

const APPIMAGE_SCRIPT: &str = r#"#!/bin/sh
# $1: xlr8's process, $2: the new file, $3: the AppImage to replace.
tries=0
while kill -0 "$1" 2>/dev/null; do
    tries=$((tries + 1))
    [ "$tries" -gt 600 ] && exit 1
    sleep 1
done
chmod +x "$2" && mv -f "$2" "$3" && exec "$3"
"#;

fn installer(install: &Install, dir: &Path, package: &Path, exe: &Path) -> io::Result<Command> {
    let pid = std::process::id().to_string();
    match install {
        Install::AppImage(image) => {
            let script = dir.join("update.sh");
            std::fs::write(&script, APPIMAGE_SCRIPT)?;
            let mut command = Command::new("sh");
            command.arg(script).arg(pid).arg(package).arg(image);
            Ok(command)
        }
        Install::Msi | Install::Portable => {
            let script = dir.join("update.ps1");
            std::fs::write(&script, WINDOWS_SCRIPT)?;
            let mut command = Command::new("powershell.exe");
            command
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass"])
                .args(["-WindowStyle", "Hidden", "-File"])
                .arg(script)
                .arg(pid)
                .arg(if *install == Install::Msi {
                    "msi"
                } else {
                    "zip"
                })
                .arg(package)
                .arg(exe);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt as _;
                // No console window of its own.
                command.creation_flags(0x0800_0000);
            }
            Ok(command)
        }
        Install::Page => Err(io::Error::other("this install is updated by hand")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("1.7.1", "v1.7.2"));
        assert!(is_newer("1.9.0", "v1.10.0"));
        assert!(!is_newer("1.7.1", "v1.7.1"));
        assert!(!is_newer("1.8.0", "v1.7.9"));
        assert!(!is_newer("1.7.1", "v1.8.0-rc1"));
        assert!(!is_newer("1.7.1", "nightly"));
    }

    #[test]
    fn the_release_gives_the_file_of_this_install() {
        let json = format!(
            r#"{{"tag_name":"v9.0.0","assets":[
                {{"name":"xlr8-v9.0.0-windows-x86_64.msi","browser_download_url":"{DOWNLOADS}v9.0.0/a.msi"}},
                {{"name":"xlr8-v9.0.0-windows-x86_64.zip","browser_download_url":"https://evil.example/a.zip"}},
                {{"name":"SHA256SUMS.txt","browser_download_url":"{DOWNLOADS}v9.0.0/SHA256SUMS.txt"}}
            ]}}"#
        );
        let release = parse_release(&json, "1.7.1", &Install::Msi).unwrap();
        assert_eq!(release.version, "9.0.0");
        assert_eq!(release.asset.unwrap().0, "xlr8-v9.0.0-windows-x86_64.msi");
        assert!(release.sums.is_some());
        // A file from elsewhere is not offered.
        let portable = parse_release(&json, "1.7.1", &Install::Portable).unwrap();
        assert_eq!(portable.asset, None);
        assert_eq!(parse_release(&json, "9.0.0", &Install::Msi), None);
    }

    #[test]
    fn checksums_are_read_by_file_name() {
        let sums = "ab12  one.zip\ncd34 *two.msi\n";
        assert_eq!(expected_digest(sums, "one.zip"), Some("ab12"));
        assert_eq!(expected_digest(sums, "two.msi"), Some("cd34"));
        assert_eq!(expected_digest(sums, "o.zip"), None);
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn only_a_real_install_replaces_itself() {
        let at = |path: &str| detect_install(Path::new(path), None);
        if cfg!(windows) {
            assert_eq!(at(r"C:\Program Files\xlr8\xlr8.exe"), Install::Msi);
            assert_eq!(at(r"D:\apps\xlr8\xlr8.exe"), Install::Portable);
            assert_eq!(at(r"C:\dev\xlr8\target\release\xlr8.exe"), Install::Page);
        } else {
            assert_eq!(at("/usr/bin/xlr8"), Install::Page);
        }
    }
}
