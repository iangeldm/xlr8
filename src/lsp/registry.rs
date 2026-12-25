//! Multi-language LSP server registry, project-root detection, and project-first
//! binary resolution with session caching (SPEC 26).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::config::{LspConfig, LspServerConfig};

use super::astro::build_astro_init_options;
use super::protocol::{LspLanguage, ServerKey};

/// Static built-in server profile.
#[derive(Debug, Clone, Copy)]
pub struct BuiltinProfile {
    pub id: &'static str,
    pub language: LspLanguage,
    pub extensions: &'static [&'static str],
    /// Candidate `(binary_name, args)` pairs tried in order.
    pub candidates: &'static [(&'static str, &'static [&'static str])],
    pub root_markers: &'static [&'static str],
    pub install_hint: &'static str,
}

/// Built-in LSP server profiles shipped by default in xlr8 (SPEC 26).
pub const BUILTIN_PROFILES: &[BuiltinProfile] = &[
    BuiltinProfile {
        id: "typescript",
        language: LspLanguage::TypeScript,
        extensions: &["ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs"],
        candidates: &[
            ("typescript-language-server", &["--stdio"]),
            ("vtsls", &["--stdio"]),
        ],
        root_markers: &["tsconfig.json", "jsconfig.json", "package.json"],
        install_hint: "npm i -g typescript typescript-language-server",
    },
    BuiltinProfile {
        id: "astro",
        language: LspLanguage::Astro,
        extensions: &["astro"],
        candidates: &[("astro-ls", &["--stdio"])],
        root_markers: &["astro.config.*", "tsconfig.json", "package.json"],
        install_hint: "npm i -D @astrojs/language-server typescript",
    },
    BuiltinProfile {
        id: "rust",
        language: LspLanguage::Rust,
        extensions: &["rs"],
        candidates: &[("rust-analyzer", &[])],
        root_markers: &["Cargo.toml"],
        install_hint: "rustup component add rust-analyzer",
    },
    BuiltinProfile {
        id: "python",
        language: LspLanguage::Python,
        extensions: &["py", "pyi"],
        candidates: &[
            ("basedpyright-langserver", &["--stdio"]),
            ("pyright-langserver", &["--stdio"]),
            ("pylsp", &[]),
        ],
        root_markers: &["pyproject.toml", "pyrightconfig.json", "setup.py", ".git"],
        install_hint: "pip install basedpyright",
    },
    BuiltinProfile {
        id: "go",
        language: LspLanguage::Go,
        extensions: &["go"],
        candidates: &[("gopls", &[])],
        root_markers: &["go.work", "go.mod"],
        install_hint: "go install golang.org/x/tools/gopls@latest",
    },
    BuiltinProfile {
        id: "html",
        language: LspLanguage::Html,
        extensions: &["html", "htm"],
        candidates: &[("vscode-html-language-server", &["--stdio"])],
        root_markers: &["package.json", ".git"],
        install_hint: "npm i -g vscode-langservers-extracted",
    },
    BuiltinProfile {
        id: "css",
        language: LspLanguage::Css,
        extensions: &["css", "scss", "less", "pcss", "postcss"],
        candidates: &[("vscode-css-language-server", &["--stdio"])],
        root_markers: &["package.json", ".git"],
        install_hint: "npm i -g vscode-langservers-extracted",
    },
    BuiltinProfile {
        id: "json",
        language: LspLanguage::Json,
        extensions: &["json", "jsonc"],
        candidates: &[("vscode-json-language-server", &["--stdio"])],
        root_markers: &["package.json", ".git"],
        install_hint: "npm i -g vscode-langservers-extracted",
    },
];

/// Fully resolved launch specification for an LSP server.
#[derive(Debug, Clone)]
pub struct ResolvedServer {
    pub key: ServerKey,
    pub server_name: String,
    pub command: String,
    pub args: Vec<String>,
    pub init_options: Option<Value>,
}

/// Resolution outcome for a file path.
#[derive(Debug, Clone)]
pub enum ResolveOutcome {
    /// No LSP profile matches this file or it is explicitly disabled.
    NotApplicable,
    /// Profile matched and binary was found.
    Found(ResolvedServer),
    /// xlr8's own installation has no TypeScript the server can use.
    NeedsRepair { key: ServerKey, server_name: String },
    /// Profile matched, but no installed binary was found.
    Missing {
        key: ServerKey,
        server_name: String,
        install_hint: String,
    },
}

/// Session cache for binary resolution keyed by `(LspLanguage, root)`.
#[derive(Debug, Default)]
pub struct BinaryCache {
    entries: HashMap<ServerKey, Option<(String, Vec<String>)>>,
}

impl BinaryCache {
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn resolve_for_file(&mut self, file: &Path, cfg: &LspConfig) -> ResolveOutcome {
        if !cfg.enabled {
            return ResolveOutcome::NotApplicable;
        }
        let ext = file
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if ext.is_empty() {
            return ResolveOutcome::NotApplicable;
        }

        // 1. Check built-in profiles first (applying any user override by profile ID).
        if let Some(profile) = BUILTIN_PROFILES
            .iter()
            .find(|p| p.extensions.contains(&ext.as_str()))
        {
            let override_cfg = cfg.servers.get(profile.id);
            if override_cfg.is_some_and(|c| c.disabled) {
                return ResolveOutcome::NotApplicable;
            }
            let markers: Vec<&str> = override_cfg
                .filter(|c| !c.root_markers.is_empty())
                .map(|c| c.root_markers.iter().map(String::as_str).collect())
                .unwrap_or_else(|| profile.root_markers.to_vec());
            let root = find_project_root(file, &markers);
            let key = ServerKey {
                language: profile.language,
                root: root.clone(),
            };

            let resolved = self
                .entries
                .entry(key.clone())
                .or_insert_with(|| resolve_profile_binary(profile, override_cfg, &root))
                .clone();

            return match resolved {
                Some((command, args)) => {
                    let user_init = override_cfg.and_then(|c| c.initialization_options.as_ref());
                    let init_options = match profile.language {
                        LspLanguage::Astro => {
                            Some(build_astro_init_options(file, &root, user_init))
                        }
                        LspLanguage::TypeScript => {
                            super::astro::build_typescript_init_options(file, &root, user_init)
                        }
                        _ => user_init.cloned(),
                    };
                    let needs_ts =
                        matches!(key.language, LspLanguage::Astro | LspLanguage::TypeScript);
                    if needs_ts
                        && !super::astro::names_typescript(init_options.as_ref())
                        && super::extensions::extensions_root()
                            .is_some_and(|dir| Path::new(&command).starts_with(dir))
                    {
                        return ResolveOutcome::NeedsRepair {
                            key,
                            server_name: profile.language.short_label().to_owned(),
                        };
                    }
                    ResolveOutcome::Found(ResolvedServer {
                        key,
                        server_name: profile.language.short_label().to_owned(),
                        command,
                        args,
                        init_options,
                    })
                }
                None => ResolveOutcome::Missing {
                    key,
                    server_name: profile.language.short_label().to_owned(),
                    install_hint: profile.install_hint.to_owned(),
                },
            };
        }

        // 2. Check custom user-defined servers in `code_editor.lsp.servers`.
        for (idx, (name, scfg)) in cfg.servers.iter().enumerate() {
            if scfg.disabled || scfg.command.as_deref().unwrap_or("").is_empty() {
                continue;
            }
            if scfg
                .extensions
                .iter()
                .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(&ext))
            {
                let markers: Vec<&str> = if scfg.root_markers.is_empty() {
                    vec![".git"]
                } else {
                    scfg.root_markers.iter().map(String::as_str).collect()
                };
                let root = find_project_root(file, &markers);
                let key = ServerKey {
                    language: LspLanguage::Custom(idx as u16),
                    root: root.clone(),
                };
                let cmd_name = scfg.command.as_deref().unwrap_or("");
                let args = scfg.args.clone();
                let resolved = self
                    .entries
                    .entry(key.clone())
                    .or_insert_with(|| {
                        resolve_binary(cmd_name, &root)
                            .map(|p| (p.to_string_lossy().into_owned(), args.clone()))
                    })
                    .clone();
                return match resolved {
                    Some((command, args)) => ResolveOutcome::Found(ResolvedServer {
                        key,
                        server_name: name.clone(),
                        command,
                        args,
                        init_options: scfg.initialization_options.clone(),
                    }),
                    None => ResolveOutcome::Missing {
                        key,
                        server_name: name.clone(),
                        install_hint: format!("Install `{cmd_name}` and ensure it is in PATH"),
                    },
                };
            }
        }

        ResolveOutcome::NotApplicable
    }
}

fn resolve_profile_binary(
    profile: &BuiltinProfile,
    override_cfg: Option<&LspServerConfig>,
    root: &Path,
) -> Option<(String, Vec<String>)> {
    if let Some(ov) = override_cfg
        && let Some(ref cmd) = ov.command
        && !cmd.trim().is_empty()
    {
        let bin = resolve_binary(cmd, root)?;
        return Some((bin.to_string_lossy().into_owned(), ov.args.clone()));
    }
    for (bin_name, default_args) in profile.candidates {
        if let Some(bin) = resolve_binary(bin_name, root) {
            let args = override_cfg
                .filter(|c| !c.args.is_empty())
                .map(|c| c.args.clone())
                .unwrap_or_else(|| default_args.iter().map(|s| (*s).to_owned()).collect());
            return Some((bin.to_string_lossy().into_owned(), args));
        }
    }
    None
}

/// Walks upwards from `file.parent()` until a directory containing any of
/// `markers` is found (supporting simple `prefix*` wildcard like `astro.config.*`).
/// Falls back to `file.parent()`.
pub fn find_project_root(file: &Path, markers: &[&str]) -> PathBuf {
    let start_dir = file.parent().unwrap_or(file);
    let mut cur = Some(start_dir);
    while let Some(dir) = cur {
        if markers.iter().any(|m| dir_has_marker(dir, m)) {
            return dir.to_path_buf();
        }
        cur = dir.parent();
    }
    start_dir.to_path_buf()
}

fn dir_has_marker(dir: &Path, marker: &str) -> bool {
    if let Some(prefix) = marker.strip_suffix('*') {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && name.starts_with(prefix)
            {
                return true;
            }
        }
        return false;
    }
    dir.join(marker).exists()
}

/// Whether xlr8 or the user installed any of the built-in servers. Reads
/// every folder of `PATH`: not for the UI thread.
pub fn any_server_installed() -> bool {
    let mut dirs = super::extensions::managed_bin_dirs();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    BUILTIN_PROFILES
        .iter()
        .flat_map(|profile| profile.candidates)
        .any(|(name, _)| {
            dirs.iter()
                .any(|dir| check_executable_in_dir(dir, name).is_some())
        })
}

/// Searches for an executable `name` first inside project-local tool directories
/// (`node_modules/.bin`, `.venv`, `venv`) and then in `PATH`.
pub fn resolve_binary(name: &str, root: &Path) -> Option<PathBuf> {
    let candidate_path = Path::new(name);
    if candidate_path.is_absolute() && candidate_path.is_file() {
        return Some(candidate_path.to_path_buf());
    }

    let mut search_dirs: Vec<PathBuf> = Vec::with_capacity(8);
    search_dirs.push(root.join("node_modules").join(".bin"));
    #[cfg(windows)]
    {
        search_dirs.push(root.join(".venv").join("Scripts"));
        search_dirs.push(root.join("venv").join("Scripts"));
    }
    #[cfg(not(windows))]
    {
        search_dirs.push(root.join(".venv").join("bin"));
        search_dirs.push(root.join("venv").join("bin"));
    }

    // Check xlr8-managed extensions (`<data_dir>/extensions/*/node_modules/.bin`, `bin`)
    // before falling back to system PATH.
    search_dirs.extend(super::extensions::managed_bin_dirs());

    if let Some(path_var) = std::env::var_os("PATH") {
        search_dirs.extend(std::env::split_paths(&path_var));
    }

    for dir in search_dirs {
        if let Some(found) = check_executable_in_dir(&dir, name) {
            return Some(found);
        }
    }
    None
}

fn check_executable_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        for ext in [".cmd", ".exe", ".bat", ""] {
            let candidate = if ext.is_empty() {
                dir.join(name)
            } else {
                dir.join(format!("{name}{ext}"))
            };
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let candidate = dir.join(name);
        if candidate.is_file() {
            Some(candidate)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_astro_root_by_wildcard_marker_and_local_binary() {
        let tmp = std::env::temp_dir().join(format!("xlr8-lsp-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let bin_dir = tmp.join("node_modules").join(".bin");
        let tsdk = tmp.join("node_modules").join("typescript").join("lib");
        let src_dir = tmp.join("src").join("pages");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::create_dir_all(&tsdk).unwrap();
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(tmp.join("astro.config.mjs"), "export default {};").unwrap();
        std::fs::write(tsdk.join("tsserver.js"), "// mock").unwrap();

        let bin_name = if cfg!(windows) {
            "astro-ls.cmd"
        } else {
            "astro-ls"
        };
        std::fs::write(bin_dir.join(bin_name), "@echo off").unwrap();

        let file = src_dir.join("index.astro");
        let mut cache = BinaryCache::default();
        let outcome = cache.resolve_for_file(&file, &LspConfig::default());
        match outcome {
            ResolveOutcome::Found(srv) => {
                assert_eq!(srv.key.language, LspLanguage::Astro);
                assert_eq!(srv.key.root, tmp);
                assert!(srv.command.contains("astro-ls"));
                assert_eq!(srv.args, vec!["--stdio"]);
                let init = srv.init_options.expect("astro init options");
                assert!(init["typescript"]["tsdk"].as_str().is_some());
            }
            other => panic!("expected Found(Astro), got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn custom_user_server_resolves_by_extension() {
        let tmp = std::env::temp_dir().join(format!("xlr8-lsp-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let bin_dir = tmp.join("node_modules").join(".bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(tmp.join("package.json"), "{}").unwrap();
        let bin_name = if cfg!(windows) {
            "vue-language-server.cmd"
        } else {
            "vue-language-server"
        };
        std::fs::write(bin_dir.join(bin_name), "@echo off").unwrap();

        let mut cfg = LspConfig::default();
        cfg.servers.insert(
            "vue".to_owned(),
            LspServerConfig {
                disabled: false,
                command: Some("vue-language-server".to_owned()),
                args: vec!["--stdio".to_owned()],
                extensions: vec!["vue".to_owned()],
                root_markers: vec!["package.json".to_owned()],
                initialization_options: None,
            },
        );
        let mut cache = BinaryCache::default();
        match cache.resolve_for_file(&tmp.join("App.vue"), &cfg) {
            ResolveOutcome::Found(srv) => {
                assert_eq!(srv.server_name, "vue");
                assert!(srv.command.contains("vue-language-server"));
            }
            other => panic!("expected custom vue server, got {other:?}"),
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
