//! Optional, user-managed Language Servers & Linters installed on demand into
//! `<data_dir>/extensions/` from the Extensions view (SPEC 26, 42).
//!
//! Keeps xlr8's binary small and idle overhead at zero while letting users
//! install or uninstall TypeScript, Astro, HTML/CSS/JSON, Rust, Python, Go, and
//! Biome tooling with a single click.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::extensions::ExtensionId;

/// What a tool is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionKind {
    Lsp,
    LinterFormatter,
}

impl ExtensionKind {
    /// The extension of xlr8 that uses it, and shows it (SPEC 42).
    pub fn owner(self) -> ExtensionId {
        match self {
            Self::Lsp => ExtensionId::LanguageServers,
            Self::LinterFormatter => ExtensionId::Linters,
        }
    }
}

/// How an extension is installed/uninstalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMethod {
    /// `npm install --prefix <ext_dir> --no-audit --no-fund <packages...>`
    Npm(&'static [&'static str]),
    /// `rustup component add/remove <component>`
    Rustup(&'static str),
    /// `GOBIN=<ext_dir>/bin go install <pkg>`
    GoInstall(&'static str),
}

/// Static descriptor for one optional language server or linter extension.
#[derive(Debug, Clone, Copy)]
pub struct ExtensionSpec {
    pub id: &'static str,
    pub title: &'static str,
    pub kind: ExtensionKind,
    pub description: &'static str,
    pub requirement: &'static str,
    /// Primary binary name checked to determine whether the extension is installed.
    pub binary: &'static str,
    pub method: InstallMethod,
}

/// Built-in catalog of the tools shown in the Extensions view.
pub const EXTENSIONS: &[ExtensionSpec] = &[
    ExtensionSpec {
        id: "typescript-lsp",
        title: "TypeScript & JavaScript (LSP)",
        kind: ExtensionKind::Lsp,
        description: "Type checking, member completions, auto-imports, hover types, Go to Definition and Quick Fixes for .ts, .tsx, .js and .jsx.",
        requirement: "Requires npm (Node.js)",
        binary: "typescript-language-server",
        method: InstallMethod::Npm(&["typescript@6", "typescript-language-server"]),
    },
    ExtensionSpec {
        id: "astro-lsp",
        title: "Astro (LSP)",
        kind: ExtensionKind::Lsp,
        description: "Frontmatter TypeScript types, Astro.props, component completions, hover and live diagnostics for .astro files (includes tsdk).",
        requirement: "Requires npm (Node.js)",
        binary: "astro-ls",
        method: InstallMethod::Npm(&["@astrojs/language-server", "typescript@6"]),
    },
    ExtensionSpec {
        id: "web-lsp",
        title: "HTML, CSS & JSON (LSP)",
        kind: ExtensionKind::Lsp,
        description: "Tag/attribute completions, CSS property IntelliSense and JSON Schema diagnostics via vscode-langservers-extracted.",
        requirement: "Requires npm (Node.js)",
        binary: "vscode-html-language-server",
        method: InstallMethod::Npm(&["vscode-langservers-extracted"]),
    },
    ExtensionSpec {
        id: "biome",
        title: "Biome (Linter & Formatter)",
        kind: ExtensionKind::LinterFormatter,
        description: "Ultra-fast linting and formatting on save for JavaScript, TypeScript, Astro, JSON and CSS alongside LSP type checking.",
        requirement: "Requires npm (Node.js)",
        binary: "biome",
        method: InstallMethod::Npm(&["@biomejs/biome"]),
    },
    ExtensionSpec {
        id: "rust-analyzer",
        title: "Rust (rust-analyzer LSP)",
        kind: ExtensionKind::Lsp,
        description: "Full Rust type inference, trait/method completions, hover docs, Go to Definition and live compiler diagnostics.",
        requirement: "Requires rustup",
        binary: "rust-analyzer",
        method: InstallMethod::Rustup("rust-analyzer"),
    },
    ExtensionSpec {
        id: "python-lsp",
        title: "Python (pyright LSP)",
        kind: ExtensionKind::Lsp,
        description: "Static type checking, member completions, hover types and live diagnostics for .py and .pyi files.",
        requirement: "Requires npm (Node.js)",
        binary: "pyright-langserver",
        method: InstallMethod::Npm(&["pyright"]),
    },
    ExtensionSpec {
        id: "go-lsp",
        title: "Go (gopls LSP)",
        kind: ExtensionKind::Lsp,
        description: "Official Go language server for type-aware completions, live diagnostics, hover and Go to Definition.",
        requirement: "Requires Go toolchain",
        binary: "gopls",
        method: InstallMethod::GoInstall("golang.org/x/tools/gopls@latest"),
    },
];

/// Current installation state of one extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionStatus {
    NotInstalled,
    /// Installed inside xlr8's managed `<data_dir>/extensions/` folder (or via rustup).
    InstalledManaged,
    /// Detected in system `PATH` (installed outside xlr8).
    InstalledExternal,
    /// Managed, but its TypeScript has no `tsserver.js` (SPEC 40).
    NeedsRepair,
    /// Install or uninstall command is currently running in the background.
    Busy,
}

/// An install (or an uninstall) that ended.
#[derive(Debug, Clone, Copy)]
pub struct EndedJob {
    pub id: &'static str,
    pub install: bool,
    /// The tool it needs and did not find.
    pub missing: Option<&'static str>,
}

/// Base directory for xlr8-managed extensions: `<data_dir>/extensions`.
pub fn extensions_root() -> Option<PathBuf> {
    crate::config::paths::Paths::detect().map(|p| p.data_dir.join("extensions"))
}

/// Directory for a specific managed extension ID.
pub fn extension_dir(id: &str) -> Option<PathBuf> {
    extensions_root().map(|r| r.join(id))
}

/// Returns all `bin` / `node_modules/.bin` directories for installed managed
/// extensions so [`crate::lsp::registry::resolve_binary`] and CLI linters find
/// them automatically without modifying the user's global `PATH`.
pub fn managed_bin_dirs() -> Vec<PathBuf> {
    let Some(root) = extensions_root() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ext in EXTENSIONS {
        let dir = root.join(ext.id);
        let npm_bin = dir.join("node_modules").join(".bin");
        if npm_bin.is_dir() {
            out.push(npm_bin);
        }
        let go_bin = dir.join("bin");
        if go_bin.is_dir() {
            out.push(go_bin);
        }
    }
    out
}

/// Returns managed `typescript/lib` directories (installed by `astro-lsp` or
/// `typescript-lsp`) as an automatic fallback for Astro's `typescript.tsdk`.
pub fn managed_tsdk_candidates() -> Vec<PathBuf> {
    let Some(root) = extensions_root() else {
        return Vec::new();
    };
    ["astro-lsp", "typescript-lsp"]
        .into_iter()
        .map(|id| {
            root.join(id)
                .join("node_modules")
                .join("typescript")
                .join("lib")
        })
        .collect()
}

/// Detects the current [`ExtensionStatus`] for every entry in [`EXTENSIONS`].
pub fn detect_all_statuses() -> Vec<(&'static str, ExtensionStatus)> {
    let root = extensions_root();
    EXTENSIONS
        .iter()
        .map(|spec| (spec.id, detect_status(spec, root.as_deref())))
        .collect()
}

fn detect_status(spec: &ExtensionSpec, root: Option<&Path>) -> ExtensionStatus {
    if let Some(root) = root {
        let dir = root.join(spec.id);
        let npm_bin = dir.join("node_modules").join(".bin");
        let go_bin = dir.join("bin");
        if has_binary_in(&npm_bin, spec.binary) || has_binary_in(&go_bin, spec.binary) {
            let wants_ts = matches!(spec.method, InstallMethod::Npm(pkgs)
                if pkgs.iter().any(|p| p.starts_with("typescript@")));
            let tsserver = dir.join("node_modules/typescript/lib/tsserver.js");
            return if wants_ts && !tsserver.is_file() {
                ExtensionStatus::NeedsRepair
            } else {
                ExtensionStatus::InstalledManaged
            };
        }
    }
    if find_in_path(spec.binary).is_some() {
        return match spec.method {
            InstallMethod::Rustup(_) => ExtensionStatus::InstalledManaged,
            _ => ExtensionStatus::InstalledExternal,
        };
    }
    ExtensionStatus::NotInstalled
}

fn has_binary_in(dir: &Path, name: &str) -> bool {
    if !dir.is_dir() {
        return false;
    }
    #[cfg(windows)]
    {
        [".cmd", ".exe", ".bat", ""]
            .iter()
            .any(|ext| dir.join(format!("{name}{ext}")).is_file())
    }
    #[cfg(not(windows))]
    {
        dir.join(name).is_file()
    }
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if has_binary_in(&dir, name) {
            return Some(dir.join(name));
        }
    }
    None
}

/// Runs a tool command silently (no console window on Windows) and returns
/// `Ok(())` on zero exit status or a concise error message.
fn run_tool(program: &str, args: &[&str], env_extra: Option<(&str, &Path)>) -> Result<(), String> {
    let mut cmd = build_silent_command(program, args);
    if let Some((k, v)) = env_extra {
        cmd.env(k, v);
    }
    let output = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("Could not launch `{program}`: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first_line = stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("command failed");
        Err(format!("`{program}` failed: {}", first_line.trim()))
    }
}

fn build_silent_command(program: &str, args: &[&str]) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = Command::new("cmd.exe");
        cmd.arg("/C")
            .arg(program)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new(program);
        cmd.args(args);
        cmd
    }
}

/// The program that installs `spec`, when it is not in `PATH`.
pub fn missing_tool(spec: &ExtensionSpec) -> Option<&'static str> {
    let (program, name) = match spec.method {
        InstallMethod::Npm(_) => ("npm", "npm (Node.js)"),
        InstallMethod::Rustup(_) => ("rustup", "rustup"),
        InstallMethod::GoInstall(_) => ("go", "Go"),
    };
    find_in_path(program).is_none().then_some(name)
}

/// Installs the extension identified by `id` into xlr8's managed directory.
/// Intended to run on a background thread (never on the UI thread).
pub fn install_extension(id: &str) -> Result<String, String> {
    let spec = EXTENSIONS
        .iter()
        .find(|e| e.id == id)
        .ok_or_else(|| format!("Unknown extension `{id}`"))?;

    match spec.method {
        InstallMethod::Npm(pkgs) => {
            let dir = extension_dir(spec.id)
                .ok_or_else(|| "Cannot determine xlr8 data directory".to_owned())?;
            std::fs::create_dir_all(&dir)
                .map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
            let dir_str = dir.to_string_lossy().into_owned();
            let mut args: Vec<&str> =
                vec!["install", "--prefix", &dir_str, "--no-audit", "--no-fund"];
            args.extend_from_slice(pkgs);
            run_tool("npm", &args, None)?;
            Ok(format!("Installed {}", spec.title))
        }
        InstallMethod::Rustup(component) => {
            run_tool("rustup", &["component", "add", component], None)?;
            Ok(format!("Installed {}", spec.title))
        }
        InstallMethod::GoInstall(pkg) => {
            let dir = extension_dir(spec.id)
                .ok_or_else(|| "Cannot determine xlr8 data directory".to_owned())?;
            let bin_dir = dir.join("bin");
            std::fs::create_dir_all(&bin_dir)
                .map_err(|e| format!("Could not create {}: {e}", bin_dir.display()))?;
            run_tool("go", &["install", pkg], Some(("GOBIN", &bin_dir)))?;
            Ok(format!("Installed {}", spec.title))
        }
    }
}

/// Uninstalls the managed extension identified by `id`.
/// Intended to run on a background thread (never on the UI thread).
pub fn uninstall_extension(id: &str) -> Result<String, String> {
    let spec = EXTENSIONS
        .iter()
        .find(|e| e.id == id)
        .ok_or_else(|| format!("Unknown extension `{id}`"))?;

    match spec.method {
        InstallMethod::Npm(_) | InstallMethod::GoInstall(_) => {
            let dir = extension_dir(spec.id)
                .ok_or_else(|| "Cannot determine xlr8 data directory".to_owned())?;
            if dir.exists() {
                std::fs::remove_dir_all(&dir)
                    .map_err(|e| format!("Could not remove {}: {e}", dir.display()))?;
            }
            Ok(format!("Uninstalled {}", spec.title))
        }
        InstallMethod::Rustup(component) => {
            run_tool("rustup", &["component", "remove", component], None)?;
            Ok(format!("Uninstalled {}", spec.title))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typescript_without_tsserver_is_not_a_good_install() {
        let root = std::env::temp_dir().join(format!("xlr8-ext-ts7-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let modules = root.join("typescript-lsp").join("node_modules");
        std::fs::create_dir_all(modules.join(".bin")).unwrap();
        std::fs::create_dir_all(modules.join("typescript").join("lib")).unwrap();
        let bin = if cfg!(windows) {
            "typescript-language-server.cmd"
        } else {
            "typescript-language-server"
        };
        std::fs::write(modules.join(".bin").join(bin), "").unwrap();
        let before = detect_status(&EXTENSIONS[0], Some(&root));
        std::fs::write(modules.join("typescript/lib/tsserver.js"), "").unwrap();
        let after = detect_status(&EXTENSIONS[0], Some(&root));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(before, ExtensionStatus::NeedsRepair);
        assert_eq!(after, ExtensionStatus::InstalledManaged);
    }

    #[test]
    fn extension_catalog_has_unique_ids_and_non_empty_metadata() {
        let mut ids = std::collections::HashSet::new();
        for ext in EXTENSIONS {
            assert!(ids.insert(ext.id), "duplicate extension id {}", ext.id);
            assert!(!ext.title.is_empty());
            assert!(!ext.description.is_empty());
            assert!(!ext.binary.is_empty());
        }
        assert!(ids.contains("typescript-lsp"));
        assert!(ids.contains("astro-lsp"));
        assert!(ids.contains("biome"));
        assert!(ids.contains("rust-analyzer"));
    }
}
