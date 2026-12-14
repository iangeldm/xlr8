//! Document formatter detection and stdin/stdout command resolution (SPEC 19).
//!
//! Formatters always receive the buffer text via `stdin` and write formatted
//! output to `stdout`, never mutating the file on disk behind the editor.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::lint::CustomFormatterConfig;
use crate::lint::cli::{
    file_ext_lower, find_ancestor_with_any, lookup_override, resolve_binary, resolve_python_binary,
    system_path_dirs, tool_name_from_command,
};

/// Fully resolved stdin→stdout formatter command ready to spawn on `lint-worker`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFormatter {
    pub tool: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
}

/// Detects the formatter for `file`, checking `overrides` (`code_editor.formatters`)
/// first and falling back to project/language auto-detection.
pub fn detect_formatter(
    file: &Path,
    project_root: Option<&Path>,
    overrides: &BTreeMap<String, CustomFormatterConfig>,
) -> Option<ResolvedFormatter> {
    let path_dirs = system_path_dirs();
    detect_formatter_with_path(file, project_root, overrides, &path_dirs)
}

fn detect_formatter_with_path(
    file: &Path,
    project_root: Option<&Path>,
    overrides: &BTreeMap<String, CustomFormatterConfig>,
    path_dirs: &[PathBuf],
) -> Option<ResolvedFormatter> {
    let file_dir = file.parent().unwrap_or_else(|| Path::new("."));
    let root = project_root.unwrap_or(file_dir);

    // 1. User overrides (`code_editor.formatters`).
    if let Some(custom) = lookup_override(file, overrides) {
        if custom.disabled || custom.command.trim().is_empty() {
            return None;
        }
        let program = resolve_binary(&custom.command, file_dir, project_root, path_dirs)?;
        let file_str = file.to_string_lossy();
        let root_str = root.to_string_lossy();
        let args = custom
            .args
            .iter()
            .map(|a| a.replace("{file}", &file_str).replace("{root}", &root_str))
            .collect();
        return Some(ResolvedFormatter {
            tool: tool_name_from_command(&custom.command),
            program,
            args,
            cwd: root.to_path_buf(),
        });
    }

    let ext = file_ext_lower(file);

    // 2. Rust: `rustfmt [--edition <edition>]`.
    if ext == "rs" {
        let program = resolve_binary("rustfmt", file_dir, project_root, path_dirs)?;
        let cargo_dir = find_ancestor_with_any(file_dir, project_root, &["Cargo.toml"]);
        let mut args = Vec::new();
        if let Some(ref dir) = cargo_dir
            && let Some(edition) = detect_rust_edition(&dir.join("Cargo.toml"))
        {
            args.push("--edition".to_string());
            args.push(edition);
        }
        return Some(ResolvedFormatter {
            tool: "rustfmt".to_string(),
            program,
            args,
            cwd: cargo_dir.unwrap_or_else(|| root.to_path_buf()),
        });
    }

    // 3. Biome (when biome.json / biome.jsonc exists) for JS/TS/JSX/TSX/JSON/JSONC/CSS.
    if matches!(
        ext.as_str(),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "json" | "jsonc" | "css"
    ) && let Some(marker_dir) =
        find_ancestor_with_any(file_dir, project_root, &["biome.json", "biome.jsonc"])
        && let Some(program) = resolve_binary("biome", file_dir, Some(&marker_dir), path_dirs)
    {
        return Some(ResolvedFormatter {
            tool: "biome".to_string(),
            program,
            args: vec![
                "format".to_string(),
                "--stdin-file-path".to_string(),
                file.to_string_lossy().into_owned(),
            ],
            cwd: marker_dir,
        });
    }

    // 4. Prettier for web / JSON / YAML / Markdown files.
    if matches!(
        ext.as_str(),
        "js" | "jsx"
            | "ts"
            | "tsx"
            | "mjs"
            | "cjs"
            | "mts"
            | "cts"
            | "json"
            | "jsonc"
            | "css"
            | "scss"
            | "less"
            | "html"
            | "htm"
            | "md"
            | "markdown"
            | "yaml"
            | "yml"
    ) && let Some(program) = resolve_binary("prettier", file_dir, project_root, path_dirs)
    {
        return Some(ResolvedFormatter {
            tool: "prettier".to_string(),
            program,
            args: vec![
                "--stdin-filepath".to_string(),
                file.to_string_lossy().into_owned(),
            ],
            cwd: root.to_path_buf(),
        });
    }

    // 5. Python: `ruff format --stdin-filename <path>`.
    if matches!(ext.as_str(), "py" | "pyi")
        && let Some(program) = resolve_python_binary("ruff", file_dir, project_root, path_dirs)
    {
        return Some(ResolvedFormatter {
            tool: "ruff".to_string(),
            program,
            args: vec![
                "format".to_string(),
                "--stdin-filename".to_string(),
                file.to_string_lossy().into_owned(),
            ],
            cwd: root.to_path_buf(),
        });
    }

    // 6. Go: `gofmt`.
    if ext == "go"
        && let Some(program) = resolve_binary("gofmt", file_dir, project_root, path_dirs)
    {
        return Some(ResolvedFormatter {
            tool: "gofmt".to_string(),
            program,
            args: Vec::new(),
            cwd: root.to_path_buf(),
        });
    }

    None
}

/// Returns a short user-facing suggestion when no formatter is installed for `file`.
pub fn suggested_formatter_hint(file: &Path) -> &'static str {
    match file_ext_lower(file).as_str() {
        "rs" => "Install rustfmt or configure code_editor.formatters",
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "json" | "jsonc" | "css" => {
            "Install biome or prettier, or configure code_editor.formatters"
        }
        "py" | "pyi" => "Install ruff or configure code_editor.formatters",
        "go" => "Install gofmt or configure code_editor.formatters",
        _ => "Configure a formatter in code_editor.formatters",
    }
}

/// Extracts `package.edition` (or `workspace.package.edition`) from `Cargo.toml`.
fn detect_rust_edition(cargo_toml: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(cargo_toml).ok()?;
    let val = toml::from_str::<toml::Value>(&raw).ok()?;
    let edition = val
        .get("package")
        .and_then(|p| p.get("edition"))
        .and_then(|e| e.as_str())
        .or_else(|| {
            val.get("workspace")
                .and_then(|w| w.get("package"))
                .and_then(|p| p.get("edition"))
                .and_then(|e| e.as_str())
        })?;
    match edition {
        "2015" | "2018" | "2021" | "2024" => Some(edition.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("xlr8-lint-fmt-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn create_fake_bin(dir: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        #[cfg(windows)]
        let file = dir.join(format!("{name}.exe"));
        #[cfg(not(windows))]
        let file = dir.join(name);
        fs::write(&file, "").unwrap();
        file
    }

    #[test]
    fn rustfmt_picks_up_cargo_edition() {
        let root = temp_dir("rustfmt");
        let bin = temp_dir("rustfmt-bin");
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nedition = \"2024\"\n",
        )
        .unwrap();
        let src = root.join("src");
        fs::create_dir_all(&src).unwrap();
        let file = src.join("main.rs");
        fs::write(&file, "fn main() {}\n").unwrap();
        let rustfmt = create_fake_bin(&bin, "rustfmt");

        let resolved = detect_formatter_with_path(
            &file,
            Some(&root),
            &BTreeMap::new(),
            std::slice::from_ref(&bin),
        )
        .expect("rustfmt should resolve");
        assert_eq!(resolved.tool, "rustfmt");
        assert_eq!(resolved.program, rustfmt);
        assert_eq!(resolved.args, vec!["--edition", "2024"]);

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&bin);
    }

    #[test]
    fn biome_preferred_over_prettier_when_biome_json_exists() {
        let root = temp_dir("biome-fmt");
        let bin = temp_dir("biome-fmt-bin");
        fs::write(root.join("biome.json"), "{}").unwrap();
        let file = root.join("app.tsx");
        fs::write(&file, "export const x = 1;\n").unwrap();
        let local_biome = create_fake_bin(&root.join("node_modules").join(".bin"), "biome");
        let _prettier = create_fake_bin(&bin, "prettier");

        let resolved = detect_formatter_with_path(
            &file,
            Some(&root),
            &BTreeMap::new(),
            std::slice::from_ref(&bin),
        )
        .expect("biome format should resolve");
        assert_eq!(resolved.tool, "biome");
        assert_eq!(resolved.program, local_biome);
        assert_eq!(
            resolved.args,
            vec!["format", "--stdin-file-path", &file.to_string_lossy()]
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&bin);
    }

    #[test]
    fn prettier_ruff_gofmt_and_custom_override_resolve() {
        let root = temp_dir("multi-fmt");
        let bin = temp_dir("multi-fmt-bin");
        let _prettier = create_fake_bin(&bin, "prettier");
        let _ruff = create_fake_bin(&bin, "ruff");
        let _gofmt = create_fake_bin(&bin, "gofmt");
        let custom_bin = create_fake_bin(&bin, "shfmt");

        let ts_file = root.join("index.ts");
        let py_file = root.join("main.py");
        let go_file = root.join("main.go");
        let sh_file = root.join("deploy.sh");

        let ts = detect_formatter_with_path(
            &ts_file,
            Some(&root),
            &BTreeMap::new(),
            std::slice::from_ref(&bin),
        )
        .unwrap();
        assert_eq!(ts.tool, "prettier");
        assert_eq!(ts.args[0], "--stdin-filepath");

        let py = detect_formatter_with_path(
            &py_file,
            Some(&root),
            &BTreeMap::new(),
            std::slice::from_ref(&bin),
        )
        .unwrap();
        assert_eq!(py.tool, "ruff");
        assert_eq!(py.args[0], "format");
        assert_eq!(py.args[1], "--stdin-filename");

        let go = detect_formatter_with_path(
            &go_file,
            Some(&root),
            &BTreeMap::new(),
            std::slice::from_ref(&bin),
        )
        .unwrap();
        assert_eq!(go.tool, "gofmt");
        assert!(go.args.is_empty());

        let mut overrides = BTreeMap::new();
        overrides.insert(
            "sh".to_string(),
            CustomFormatterConfig {
                command: "shfmt".to_string(),
                args: vec!["-filename".to_string(), "{file}".to_string()],
                disabled: false,
            },
        );
        let sh = detect_formatter_with_path(
            &sh_file,
            Some(&root),
            &overrides,
            std::slice::from_ref(&bin),
        )
        .unwrap();
        assert_eq!(sh.tool, "shfmt");
        assert_eq!(sh.program, custom_bin);
        assert_eq!(sh.args[1], sh_file.to_string_lossy());

        overrides.get_mut("sh").unwrap().disabled = true;
        assert!(
            detect_formatter_with_path(
                &sh_file,
                Some(&root),
                &overrides,
                std::slice::from_ref(&bin)
            )
            .is_none()
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&bin);
    }
}
