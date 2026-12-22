//! Tool, shell, editor and database logos for the sessions, the status bar,
//! the menus and Stats.
//!
//! Each logo is the tool's official artwork (`assets/brands/svg/`, see
//! `assets/brands/LICENSE.md`), packed by `scripts/brands.py` into
//! `assets/brands/<name>.bin`: 128 px, at most 24 colors with an alpha per
//! pixel, in a variant for dark backgrounds and, when the artwork has one,
//! another for light backgrounds. The interface draws each color as a layer
//! of the one-channel glyph atlas, like the xlr8 logo (`ui::logo`), so the
//! logos keep their own colors.
//!
//! [`detect`] maps a running command line (or a terminal title) to the tool
//! it runs; [`running_label`] gives the name a tab shows for it.

use crate::config::theme::Rgb;
use crate::shell::profiles::{Profile, ShellKind};

use super::logo::{Layer, decode_xlb1, layers_of};

/// Largest size a logo is drawn at (its packed side).
pub const MAX_SIZE: u16 = 128;

/// A logo the interface can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Brand {
    Claude,
    Gemini,
    OpenAi,
    Codex,
    OpenCode,
    Copilot,
    Ollama,
    Cursor,
    Amp,
    Qwen,
    Antigravity,
    Pnpm,
    Npm,
    Node,
    Yarn,
    Bun,
    Deno,
    Python,
    Docker,
    Git,
    Bash,
    PowerShell,
    Rust,
    Go,
    Vite,
    Windows,
    VsCode,
    Zed,
    Sublime,
    IntelliJ,
    RustRover,
    WebStorm,
    PyCharm,
    GoLand,
    CLion,
    Windsurf,
    Neovim,
    Vim,
    Helix,
    Sqlite,
    Postgres,
}

impl Brand {
    pub const ALL: [Brand; 41] = [
        Brand::Claude,
        Brand::Gemini,
        Brand::OpenAi,
        Brand::Codex,
        Brand::OpenCode,
        Brand::Copilot,
        Brand::Ollama,
        Brand::Cursor,
        Brand::Amp,
        Brand::Qwen,
        Brand::Antigravity,
        Brand::Pnpm,
        Brand::Npm,
        Brand::Node,
        Brand::Yarn,
        Brand::Bun,
        Brand::Deno,
        Brand::Python,
        Brand::Docker,
        Brand::Git,
        Brand::Bash,
        Brand::PowerShell,
        Brand::Rust,
        Brand::Go,
        Brand::Vite,
        Brand::Windows,
        Brand::VsCode,
        Brand::Zed,
        Brand::Sublime,
        Brand::IntelliJ,
        Brand::RustRover,
        Brand::WebStorm,
        Brand::PyCharm,
        Brand::GoLand,
        Brand::CLion,
        Brand::Windsurf,
        Brand::Neovim,
        Brand::Vim,
        Brand::Helix,
        Brand::Sqlite,
        Brand::Postgres,
    ];

    /// The packed artwork (`scripts/brands.py`).
    pub fn data(self) -> &'static [u8] {
        match self {
            Brand::Claude => include_bytes!("../../assets/brands/claude.bin"),
            Brand::Gemini => include_bytes!("../../assets/brands/gemini.bin"),
            Brand::OpenAi => include_bytes!("../../assets/brands/openai.bin"),
            Brand::Codex => include_bytes!("../../assets/brands/codex.bin"),
            Brand::OpenCode => include_bytes!("../../assets/brands/opencode.bin"),
            Brand::Copilot => include_bytes!("../../assets/brands/copilot.bin"),
            Brand::Ollama => include_bytes!("../../assets/brands/ollama.bin"),
            Brand::Cursor => include_bytes!("../../assets/brands/cursor.bin"),
            Brand::Amp => include_bytes!("../../assets/brands/amp.bin"),
            Brand::Qwen => include_bytes!("../../assets/brands/qwen.bin"),
            Brand::Antigravity => include_bytes!("../../assets/brands/antigravity.bin"),
            Brand::Pnpm => include_bytes!("../../assets/brands/pnpm.bin"),
            Brand::Npm => include_bytes!("../../assets/brands/npm.bin"),
            Brand::Node => include_bytes!("../../assets/brands/node.bin"),
            Brand::Yarn => include_bytes!("../../assets/brands/yarn.bin"),
            Brand::Bun => include_bytes!("../../assets/brands/bun.bin"),
            Brand::Deno => include_bytes!("../../assets/brands/deno.bin"),
            Brand::Python => include_bytes!("../../assets/brands/python.bin"),
            Brand::Docker => include_bytes!("../../assets/brands/docker.bin"),
            Brand::Git => include_bytes!("../../assets/brands/git.bin"),
            Brand::Bash => include_bytes!("../../assets/brands/bash.bin"),
            Brand::PowerShell => include_bytes!("../../assets/brands/powershell.bin"),
            Brand::Rust => include_bytes!("../../assets/brands/rust.bin"),
            Brand::Go => include_bytes!("../../assets/brands/go.bin"),
            Brand::Vite => include_bytes!("../../assets/brands/vite.bin"),
            Brand::Windows => include_bytes!("../../assets/brands/windows.bin"),
            Brand::VsCode => include_bytes!("../../assets/brands/vscode.bin"),
            Brand::Zed => include_bytes!("../../assets/brands/zed.bin"),
            Brand::Sublime => include_bytes!("../../assets/brands/sublime.bin"),
            Brand::IntelliJ => include_bytes!("../../assets/brands/intellij.bin"),
            Brand::RustRover => include_bytes!("../../assets/brands/rustrover.bin"),
            Brand::WebStorm => include_bytes!("../../assets/brands/webstorm.bin"),
            Brand::PyCharm => include_bytes!("../../assets/brands/pycharm.bin"),
            Brand::GoLand => include_bytes!("../../assets/brands/goland.bin"),
            Brand::CLion => include_bytes!("../../assets/brands/clion.bin"),
            Brand::Windsurf => include_bytes!("../../assets/brands/windsurf.bin"),
            Brand::Neovim => include_bytes!("../../assets/brands/neovim.bin"),
            Brand::Vim => include_bytes!("../../assets/brands/vim.bin"),
            Brand::Helix => include_bytes!("../../assets/brands/helix.bin"),
            Brand::Sqlite => include_bytes!("../../assets/brands/sqlite.bin"),
            Brand::Postgres => include_bytes!("../../assets/brands/postgres.bin"),
        }
    }

    /// The color layers of the logo at `size` px, in the variant for a
    /// light (`light`) or dark background.
    pub fn layers(self, light: bool, size: u16) -> Vec<Layer> {
        match decode_xlb1(self.data(), light) {
            Some(img) => layers_of(
                usize::from(img.side),
                &img.palette,
                &img.index,
                &img.alpha,
                size.clamp(1, MAX_SIZE),
            ),
            None => {
                log::warn!("brand {self:?}: malformed logo data");
                Vec::new()
            }
        }
    }

    /// The brand's main color, for accents next to the logo (Stats bars).
    /// Monochrome brands are a neutral grey.
    pub fn color(self) -> Rgb {
        let hex = match self {
            Brand::Claude => 0xd97757,
            Brand::Gemini => 0x4f8df9,
            Brand::OpenAi
            | Brand::Codex
            | Brand::OpenCode
            | Brand::Copilot
            | Brand::Ollama
            | Brand::Cursor
            | Brand::Qwen
            | Brand::Rust
            | Brand::Bash
            | Brand::Deno
            | Brand::Zed
            | Brand::Windsurf => 0xa3a3a3,
            Brand::Amp => 0x2f5fff,
            Brand::Antigravity => 0x3186ff,
            Brand::Pnpm => 0xf9ad00,
            Brand::Npm => 0xcb3837,
            Brand::Node => 0x5fa04e,
            Brand::Yarn => 0x2c8ebb,
            Brand::Bun => 0xfbf0df,
            Brand::Python => 0xffd43b,
            Brand::Docker => 0x1d63ed,
            Brand::Git => 0xf05032,
            Brand::PowerShell => 0x5391fe,
            Brand::Go => 0x00add8,
            Brand::Vite => 0x863bff,
            Brand::Windows => 0x00a4ef,
            Brand::VsCode => 0x0098ff,
            Brand::Sublime => 0xff9800,
            Brand::IntelliJ => 0x087cfa,
            Brand::RustRover => 0xff0c5c,
            Brand::WebStorm => 0x07c3f2,
            Brand::PyCharm => 0x21d789,
            Brand::GoLand => 0xb74af7,
            Brand::CLion => 0x22d88f,
            Brand::Neovim => 0x57a143,
            Brand::Vim => 0x019833,
            Brand::Helix => 0x55c5e4,
            Brand::Sqlite => 0x0f80cc,
            Brand::Postgres => 0x336791,
        };
        Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
    }

    /// The name Remote sends, and the web app's file name (SPEC 33).
    pub fn name(self) -> String {
        format!("{self:?}").to_ascii_lowercase()
    }

    /// Stable index, for the atlas key.
    pub fn index(self) -> u8 {
        Brand::ALL.iter().position(|&b| b == self).unwrap_or(0) as u8
    }
}

/// Program name of a command line: the first word that is not an
/// environment assignment, without its directory or `.exe`/`.cmd`, in
/// lowercase. `npx`, `pnpm dlx` and `bunx` wrappers are looked through.
fn program(command: &str) -> Option<(String, Vec<&str>)> {
    let mut words = command
        .split_whitespace()
        .skip_while(|w| w.contains('=') && !w.starts_with('-'));
    let first = words.next()?;
    let rest: Vec<&str> = words.collect();
    let name = first
        .trim_matches(['"', '\''])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let name = ["exe", "cmd", "ps1", "bat"]
        .iter()
        .find_map(|ext| name.strip_suffix(&format!(".{ext}")).map(str::to_owned))
        .unwrap_or(name);
    if name.is_empty() {
        return None;
    }
    Some((name, rest))
}

/// The AI agent a program name is, with its display name.
fn agent(name: &str) -> Option<(Brand, &'static str)> {
    let name = name.trim_start_matches('@');
    Some(match name {
        "claude" | "anthropic-ai/claude-code" | "claude-code" => (Brand::Claude, "Claude Code"),
        "gemini" | "google/gemini-cli" | "gemini-cli" => (Brand::Gemini, "Gemini CLI"),
        "codex" | "openai/codex" => (Brand::Codex, "Codex CLI"),
        "cursor-agent" | "cursor" => (Brand::Cursor, "Cursor Agent"),
        "amp" | "sourcegraph/amp" => (Brand::Amp, "Amp"),
        "qwen" | "qwen-code/qwen-code" | "qwen-code" => (Brand::Qwen, "Qwen Code"),
        "opencode" | "opencode-ai" => (Brand::OpenCode, "OpenCode"),
        "copilot" | "github/copilot" => (Brand::Copilot, "Copilot CLI"),
        "agy" | "antigravity" => (Brand::Antigravity, "Antigravity"),
        "ollama" => (Brand::Ollama, "Ollama"),
        _ => return None,
    })
}

/// The tool a command line runs, if xlr8 has its logo.
pub fn detect(command: &str) -> Option<Brand> {
    let (name, rest) = program(command)?;
    // `npx claude`, `pnpm dlx @google/gemini-cli`, `bunx opencode`.
    let wrapped = match name.as_str() {
        "npx" | "bunx" => rest.iter().find(|w| !w.starts_with('-')).copied(),
        "pnpm" | "yarn" if rest.first() == Some(&"dlx") => rest.get(1).copied(),
        _ => None,
    };
    if let Some((brand, _)) = wrapped.and_then(|w| agent(&w.to_ascii_lowercase())) {
        return Some(brand);
    }
    if let Some((brand, _)) = agent(&name) {
        return Some(brand);
    }
    Some(match name.as_str() {
        "pnpm" => Brand::Pnpm,
        "npm" | "npx" => Brand::Npm,
        "node" | "nodemon" | "tsx" | "ts-node" => Brand::Node,
        "yarn" => Brand::Yarn,
        "bun" | "bunx" => Brand::Bun,
        "deno" => Brand::Deno,
        "python" | "python3" | "py" | "pip" | "pip3" | "uv" | "uvx" | "poetry" => Brand::Python,
        "docker" | "docker-compose" | "podman" => Brand::Docker,
        "git" | "lazygit" | "gh" => Brand::Git,
        "cargo" | "rustc" | "rustup" => Brand::Rust,
        "go" => Brand::Go,
        "vite" => Brand::Vite,
        "bash" | "sh" => Brand::Bash,
        "pwsh" | "powershell" => Brand::PowerShell,
        _ => return None,
    })
}

/// The logo of an external editor (`files::editors`), if xlr8 has it: the
/// others keep a generic icon.
pub fn editor_brand(id: &str) -> Option<Brand> {
    Some(match id {
        "vscode" => Brand::VsCode,
        "cursor" => Brand::Cursor,
        "zed" => Brand::Zed,
        "sublime" => Brand::Sublime,
        "jetbrains:idea" => Brand::IntelliJ,
        "jetbrains:rustrover" => Brand::RustRover,
        "jetbrains:webstorm" => Brand::WebStorm,
        "jetbrains:pycharm" => Brand::PyCharm,
        "jetbrains:goland" => Brand::GoLand,
        "jetbrains:clion" => Brand::CLion,
        "windsurf" => Brand::Windsurf,
        "antigravity" => Brand::Antigravity,
        "nvim" => Brand::Neovim,
        "vim" => Brand::Vim,
        "helix" => Brand::Helix,
        _ => return None,
    })
}

/// The name a tab shows while `command` runs: the agent's name for an AI
/// agent (`Claude Code`), otherwise the program and its first argument
/// (`pnpm dev`, `cargo run`).
pub fn running_label(command: &str) -> Option<String> {
    let (name, rest) = program(command)?;
    let wrapped = match name.as_str() {
        "npx" | "bunx" => rest.iter().find(|w| !w.starts_with('-')).copied(),
        "pnpm" | "yarn" if rest.first() == Some(&"dlx") => rest.get(1).copied(),
        _ => None,
    };
    if let Some((_, label)) = wrapped
        .and_then(|w| agent(&w.to_ascii_lowercase()))
        .or_else(|| agent(&name))
    {
        return Some(label.to_owned());
    }
    let mut label = name;
    if let Some(arg) = rest.iter().find(|w| !w.starts_with('-'))
        && arg.chars().count() <= 24
        && !arg.contains(['/', '\\'])
    {
        label.push(' ');
        label.push_str(arg);
    }
    Some(label)
}

/// The logo of a shell profile: Bash, PowerShell, `cmd` (Windows); other
/// shells keep the generic terminal icon.
pub fn shell_brand(profile: &Profile) -> Option<Brand> {
    match profile.kind() {
        ShellKind::Bash => Some(Brand::Bash),
        ShellKind::Pwsh | ShellKind::PowerShell => Some(Brand::PowerShell),
        ShellKind::Other => {
            let text = profile.command.to_string_lossy().to_ascii_lowercase();
            let name = text.rsplit(['/', '\\']).next().unwrap_or_default();
            (name == "cmd" || name == "cmd.exe").then_some(Brand::Windows)
        }
        ShellKind::Zsh | ShellKind::Fish => None,
    }
}

/// Display name of a shell profile's program: `Bash`, `PowerShell`,
/// `Command Prompt`, `Zsh`, `Fish`.
pub fn shell_label(profile: &Profile) -> Option<&'static str> {
    match profile.kind() {
        ShellKind::Bash => Some("Bash"),
        ShellKind::Pwsh | ShellKind::PowerShell => Some("PowerShell"),
        ShellKind::Zsh => Some("Zsh"),
        ShellKind::Fish => Some("Fish"),
        ShellKind::Other => {
            let text = profile.command.to_string_lossy().to_ascii_lowercase();
            let name = text.rsplit(['/', '\\']).next().unwrap_or_default();
            (name == "cmd" || name == "cmd.exe").then_some("Command Prompt")
        }
    }
}

/// Whether a terminal title is only a path or an executable (`C:/Program
/// Files/Git/bin/bash.exe`, `MINGW64:/c/Users/me`, `~/dev`): such titles say
/// nothing a tab does not already show and are not used.
pub fn is_path_title(title: &str) -> bool {
    let t = title.trim();
    let lower = t.to_ascii_lowercase();
    lower.ends_with(".exe")
        || t.starts_with('/')
        || t.starts_with('~')
        || t.contains(":\\")
        || t.contains(":/")
        || (t.contains('\\') && !t.contains(' '))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_web_app_has_every_logo() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("website/public/brands");
        // Editors and databases are not in the web app: it only shows what a
        // session runs, and `detect` never returns them.
        let sessions = Brand::ALL.iter().position(|&b| b == Brand::Windows);
        for brand in &Brand::ALL[..=sessions.expect("the last session logo")] {
            let file = folder.join(format!("{}.svg", brand.name()));
            assert!(file.is_file(), "{}", file.display());
        }
    }
    use std::path::PathBuf;

    #[test]
    fn every_logo_decodes_in_both_variants() {
        for brand in Brand::ALL {
            for light in [false, true] {
                let img = decode_xlb1(brand.data(), light).expect("valid logo data");
                assert_eq!(img.side, MAX_SIZE, "{brand:?}");
                let ink: u64 = img.alpha.iter().map(|&a| u64::from(a)).sum();
                assert!(ink > 255 * 64, "{brand:?} is empty");
                let layers = brand.layers(light, 20);
                assert!(!layers.is_empty(), "{brand:?}");
                assert!(layers.iter().all(|l| l.mask.len() == 400));
            }
        }
    }

    #[test]
    fn detects_agents_servers_and_wrappers() {
        assert_eq!(detect("claude"), Some(Brand::Claude));
        assert_eq!(detect("claude --resume"), Some(Brand::Claude));
        assert_eq!(detect("npx @google/gemini-cli"), Some(Brand::Gemini));
        assert_eq!(detect("gemini"), Some(Brand::Gemini));
        assert_eq!(detect("codex exec fix"), Some(Brand::Codex));
        assert_eq!(detect("cursor-agent"), Some(Brand::Cursor));
        assert_eq!(detect("opencode"), Some(Brand::OpenCode));
        assert_eq!(detect("agy"), Some(Brand::Antigravity));
        assert_eq!(detect("pnpm dev"), Some(Brand::Pnpm));
        assert_eq!(detect("pnpm dlx opencode"), Some(Brand::OpenCode));
        assert_eq!(detect("NODE_ENV=dev node server.js"), Some(Brand::Node));
        assert_eq!(detect(r"C:\tools\Cargo.EXE run"), Some(Brand::Rust));
        assert_eq!(detect("ls -la"), None);
        assert_eq!(detect("   "), None);
    }

    #[test]
    fn running_labels() {
        assert_eq!(running_label("claude").as_deref(), Some("Claude Code"));
        assert_eq!(
            running_label("npx @google/gemini-cli").as_deref(),
            Some("Gemini CLI")
        );
        assert_eq!(
            running_label("pnpm dev --port 3000").as_deref(),
            Some("pnpm dev")
        );
        assert_eq!(running_label("cargo run").as_deref(), Some("cargo run"));
        assert_eq!(running_label("vim src/main.rs").as_deref(), Some("vim"));
        assert_eq!(running_label("htop").as_deref(), Some("htop"));
    }

    #[test]
    fn shells_and_path_titles() {
        let bash = Profile::detected(
            "Git Bash",
            PathBuf::from(r"C:\Program Files\Git\bin\bash.exe"),
        );
        assert_eq!(shell_brand(&bash), Some(Brand::Bash));
        assert_eq!(shell_label(&bash), Some("Bash"));
        let cmd = Profile::detected("cmd", PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        assert_eq!(shell_brand(&cmd), Some(Brand::Windows));
        assert!(is_path_title("C:/Program Files/Git/bin/bash.exe"));
        assert!(is_path_title("MINGW64:/c/Users/me/dev"));
        assert!(is_path_title("~/dev/xlr8"));
        assert!(is_path_title(r"C:\Windows\system32\cmd.exe"));
        assert!(!is_path_title("vim main.rs"));
        assert!(!is_path_title("✳ Fix the parser"));
    }

    #[test]
    fn every_known_editor_has_its_logo_or_a_generic_icon() {
        // No official source, or a licence that does not fit (SPEC 39).
        let generic = ["notepadpp", "kate", "gedit", "notepad"];
        for spec in crate::files::editors::SPECS {
            let ids: Vec<String> = if spec.id == "jetbrains" {
                let id = |script| format!("jetbrains:{script}");
                spec.path_names.iter().map(id).collect()
            } else {
                vec![spec.id.to_owned()]
            };
            for id in ids {
                let expected = !generic.contains(&id.as_str());
                assert_eq!(editor_brand(&id).is_some(), expected, "{id}");
            }
        }
        assert_eq!(editor_brand("custom"), None);
    }
}
