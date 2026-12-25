//! The strip over the editor that offers a missing language server (SPEC 40).

use std::path::Path;

use super::extensions::{EXTENSIONS, ExtensionSpec};
use super::protocol::{LspLanguage, ServerState};
use super::registry::BUILTIN_PROFILES;

/// The button of a [`LspStrip`], besides **Dismiss**.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripAction {
    Install,
    Repair,
    /// Opens the tools of Language Servers.
    Settings,
    /// Turns Language Servers on (SPEC 42).
    TurnOn,
}

impl StripAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Repair => "Repair",
            Self::Settings => "Open Extensions",
            Self::TurnOn => "Turn on",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspStrip {
    pub language: LspLanguage,
    pub message: String,
    pub action: Option<StripAction>,
}

/// An installation started from Settings or a strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallState {
    Running,
    /// The tool that installs it (`npm`…) is not in `PATH`.
    NoTool(&'static str),
}

/// The tool that serves `language`.
pub fn extension_for(language: LspLanguage) -> Option<&'static ExtensionSpec> {
    let id = match language {
        LspLanguage::TypeScript => "typescript-lsp",
        LspLanguage::Astro => "astro-lsp",
        LspLanguage::Html | LspLanguage::Css | LspLanguage::Json => "web-lsp",
        LspLanguage::Rust => "rust-analyzer",
        LspLanguage::Python => "python-lsp",
        LspLanguage::Go => "go-lsp",
        LspLanguage::Custom(_) => return None,
    };
    EXTENSIONS.iter().find(|e| e.id == id)
}

fn language_name(language: LspLanguage) -> &'static str {
    match language {
        LspLanguage::TypeScript => "TypeScript",
        LspLanguage::Astro => "Astro",
        LspLanguage::Html => "HTML",
        LspLanguage::Css => "CSS",
        LspLanguage::Json => "JSON",
        LspLanguage::Rust => "Rust",
        LspLanguage::Python => "Python",
        LspLanguage::Go => "Go",
        LspLanguage::Custom(_) => "custom",
    }
}

fn what_it_gives(language: LspLanguage) -> &'static str {
    match language {
        LspLanguage::Html | LspLanguage::Css | LspLanguage::Json => "Completions and errors",
        _ => "Types and imports",
    }
}

/// The strip for `path` while Language Servers is off (SPEC 42); only for
/// what has a server.
pub fn turn_on_strip(path: &Path) -> Option<LspStrip> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let profile = BUILTIN_PROFILES
        .iter()
        .find(|p| p.extensions.contains(&ext.as_str()))?;
    let what = what_it_gives(profile.language);
    Some(LspStrip {
        language: profile.language,
        message: format!("{what} for .{ext} need Language Servers."),
        action: Some(StripAction::TurnOn),
    })
}

/// The strip for a file of extension `ext` whose server is in `state`.
/// `None` while there is nothing to say, or once dismissed.
pub fn strip_for(
    language: LspLanguage,
    ext: &str,
    state: &ServerState,
    install: Option<InstallState>,
    dismissed: bool,
) -> Option<LspStrip> {
    let repair = match state {
        ServerState::Unavailable { .. } => false,
        ServerState::NeedsRepair => true,
        _ => return None,
    };
    if dismissed {
        return None;
    }
    let name = language_name(language);
    let (message, action) = match (install, state) {
        (Some(InstallState::Running), _) => (
            format!("Installing the {name} language server\u{2026}"),
            None,
        ),
        (Some(InstallState::NoTool(tool)), _) => (
            format!("{tool} is needed to install the {name} language server."),
            Some(StripAction::Settings),
        ),
        (None, ServerState::Unavailable { install_hint }) if extension_for(language).is_none() => (
            format!("The language server for .{ext} was not found. {install_hint}"),
            None,
        ),
        (None, _) if repair => (
            format!("Types and imports for .{ext} need TypeScript 6 in the {name} extension."),
            Some(StripAction::Repair),
        ),
        (None, _) => {
            let what = what_it_gives(language);
            (
                format!("{what} for .{ext} need the {name} language server."),
                Some(StripAction::Install),
            )
        }
    };
    Some(LspStrip {
        language,
        message,
        action,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn missing() -> ServerState {
        ServerState::Unavailable {
            install_hint: "npm i".to_owned(),
        }
    }

    #[test]
    fn a_missing_server_is_offered_until_it_is_dismissed() {
        let strip = |dismissed| strip_for(LspLanguage::Astro, "astro", &missing(), None, dismissed);
        let shown = strip(false).expect("a strip");
        assert_eq!(
            shown.message,
            "Types and imports for .astro need the Astro language server."
        );
        assert_eq!(shown.action, Some(StripAction::Install));
        assert_eq!(strip(true), None);
    }

    #[test]
    fn lsp_off_is_offered_only_for_what_has_a_server() {
        let strip = turn_on_strip(Path::new("src/Main.TS")).expect("a strip");
        assert_eq!(
            strip.message,
            "Types and imports for .ts need Language Servers."
        );
        assert_eq!(strip.action, Some(StripAction::TurnOn));
        for path in ["notes.txt", "Makefile", "a.toml"] {
            assert_eq!(turn_on_strip(Path::new(path)), None, "{path}");
        }
    }

    #[test]
    fn a_running_or_starting_server_has_no_strip() {
        for state in [
            ServerState::Ready,
            ServerState::Starting,
            ServerState::Failed("x".to_owned()),
        ] {
            assert_eq!(
                strip_for(LspLanguage::TypeScript, "tsx", &state, None, false),
                None
            );
        }
    }

    #[test]
    fn an_install_can_run_or_miss_its_tool() {
        let strip = |install| {
            strip_for(LspLanguage::Css, "css", &missing(), Some(install), false).expect("a strip")
        };
        assert_eq!(strip(InstallState::Running).action, None);
        let no_npm = strip(InstallState::NoTool("npm (Node.js)"));
        assert!(no_npm.message.starts_with("npm (Node.js) is needed"));
        assert_eq!(no_npm.action, Some(StripAction::Settings));
    }

    #[test]
    fn a_typescript_without_tsserver_offers_the_repair() {
        let state = ServerState::NeedsRepair;
        let strip = strip_for(LspLanguage::TypeScript, "ts", &state, None, false).expect("a strip");
        assert_eq!(strip.action, Some(StripAction::Repair));
    }

    #[test]
    fn a_server_xlr8_cannot_install_shows_only_its_hint() {
        let strip = strip_for(LspLanguage::Custom(0), "zig", &missing(), None, false);
        let strip = strip.expect("a strip");
        assert!(strip.action.is_none() && strip.message.contains("npm i"));
    }

    #[test]
    fn every_built_in_language_has_an_extension() {
        for profile in super::super::registry::BUILTIN_PROFILES {
            assert!(extension_for(profile.language).is_some(), "{}", profile.id);
        }
    }
}
