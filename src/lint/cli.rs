//! External CLI linter detection and output parsers (SPEC 19).
//!
//! Supports auto-detected project linters (`biome`, `eslint`, `tsc`, `ruff`,
//! `cargo check`) and user-configured overrides in `code_editor.linters`
//! (including custom `regex` output parsing).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use regex::Regex;

use crate::lint::{CustomLinterConfig, Diagnostic, DiagnosticSource, LinterOutputFormat, Severity};

/// Maximum diagnostics parsed from a single CLI linter invocation.
const MAX_CLI_DIAGNOSTICS: usize = 200;

/// Fully resolved CLI linter command ready to spawn on `lint-worker`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLinter {
    pub tool: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub format: LinterOutputFormat,
    pub pattern: Option<String>,
}

/// Detects the appropriate CLI linter for `file`, checking `overrides` first
/// and then auto-detecting project markers and local/PATH binaries.
///
/// Returns `None` silently when the linter is disabled or no matching tool is
/// installed.
pub fn detect_linter(
    file: &Path,
    project_root: Option<&Path>,
    overrides: &BTreeMap<String, CustomLinterConfig>,
) -> Option<ResolvedLinter> {
    let path_dirs = system_path_dirs();
    detect_linter_with_path(file, project_root, overrides, &path_dirs)
}

fn detect_linter_with_path(
    file: &Path,
    project_root: Option<&Path>,
    overrides: &BTreeMap<String, CustomLinterConfig>,
    path_dirs: &[PathBuf],
) -> Option<ResolvedLinter> {
    let file_dir = file.parent().unwrap_or_else(|| Path::new("."));
    let root = project_root.unwrap_or(file_dir);

    // 1. Check user overrides (`code_editor.linters`).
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
        let tool = tool_name_from_command(&custom.command);
        return Some(ResolvedLinter {
            tool,
            program,
            args,
            cwd: root.to_path_buf(),
            format: custom.format,
            pattern: custom.pattern.clone(),
        });
    }

    let ext = file_ext_lower(file);

    // 2. Biome (JS/TS/Astro/JSON/JSONC/CSS when biome.json or biome.jsonc exists).
    if matches!(
        ext.as_str(),
        "js" | "jsx"
            | "ts"
            | "tsx"
            | "mjs"
            | "cjs"
            | "mts"
            | "cts"
            | "astro"
            | "json"
            | "jsonc"
            | "css"
    ) && let Some(marker_dir) =
        find_ancestor_with_any(file_dir, project_root, &["biome.json", "biome.jsonc"])
        && let Some(program) = resolve_binary("biome", file_dir, Some(&marker_dir), path_dirs)
    {
        return Some(ResolvedLinter {
            tool: "biome".to_string(),
            program,
            args: vec![
                "lint".to_string(),
                "--reporter=json".to_string(),
                file.to_string_lossy().into_owned(),
            ],
            cwd: marker_dir,
            format: LinterOutputFormat::Biome,
            pattern: None,
        });
    }

    // 3. ESLint (JS/TS/Astro when eslint.config.* or .eslintrc* exists and Biome didn't match).
    if matches!(
        ext.as_str(),
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "astro"
    ) && let Some(marker_dir) = find_ancestor_with_any(
        file_dir,
        project_root,
        &[
            "eslint.config.js",
            "eslint.config.mjs",
            "eslint.config.cjs",
            "eslint.config.ts",
            "eslint.config.mts",
            "eslint.config.cts",
            ".eslintrc",
            ".eslintrc.js",
            ".eslintrc.cjs",
            ".eslintrc.json",
            ".eslintrc.yml",
            ".eslintrc.yaml",
        ],
    ) && let Some(program) = resolve_binary("eslint", file_dir, Some(&marker_dir), path_dirs)
    {
        return Some(ResolvedLinter {
            tool: "eslint".to_string(),
            program,
            args: vec![
                "--format".to_string(),
                "json".to_string(),
                file.to_string_lossy().into_owned(),
            ],
            cwd: marker_dir,
            format: LinterOutputFormat::Eslint,
            pattern: None,
        });
    }

    // 4. TypeScript (`tsc`) when tsconfig.json exists.
    if matches!(ext.as_str(), "ts" | "tsx" | "mts" | "cts")
        && let Some(marker_dir) = find_ancestor_with_any(file_dir, project_root, &["tsconfig.json"])
        && let Some(program) = resolve_binary("tsc", file_dir, Some(&marker_dir), path_dirs)
    {
        return Some(ResolvedLinter {
            tool: "tsc".to_string(),
            program,
            args: vec![
                "--noEmit".to_string(),
                "--pretty".to_string(),
                "false".to_string(),
            ],
            cwd: marker_dir,
            format: LinterOutputFormat::Tsc,
            pattern: None,
        });
    }

    // 5. Ruff (Python).
    if matches!(ext.as_str(), "py" | "pyi")
        && let Some(program) = resolve_python_binary("ruff", file_dir, project_root, path_dirs)
    {
        return Some(ResolvedLinter {
            tool: "ruff".to_string(),
            program,
            args: vec![
                "check".to_string(),
                "--output-format".to_string(),
                "json".to_string(),
                file.to_string_lossy().into_owned(),
            ],
            cwd: root.to_path_buf(),
            format: LinterOutputFormat::Ruff,
            pattern: None,
        });
    }

    // 6. Rust (`cargo check`) when Cargo.toml exists.
    if ext == "rs"
        && let Some(marker_dir) = find_ancestor_with_any(file_dir, project_root, &["Cargo.toml"])
        && let Some(program) = resolve_binary("cargo", file_dir, Some(&marker_dir), path_dirs)
    {
        return Some(ResolvedLinter {
            tool: "cargo".to_string(),
            program,
            args: vec!["check".to_string(), "--message-format=json".to_string()],
            cwd: marker_dir,
            format: LinterOutputFormat::Cargo,
            pattern: None,
        });
    }

    None
}

/// Looks up a user override in `map` by extension (with or without leading dot),
/// language alias, or file name (case-insensitive).
pub(crate) fn lookup_override<'a, T>(file: &Path, map: &'a BTreeMap<String, T>) -> Option<&'a T> {
    if map.is_empty() {
        return None;
    }
    let ext = file_ext_lower(file);
    let dot_ext = if ext.is_empty() {
        String::new()
    } else {
        format!(".{ext}")
    };
    let lang = lang_alias_for_ext(&ext);
    let file_name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    for (key, value) in map {
        let k = key.trim().to_ascii_lowercase();
        if (!ext.is_empty() && (k == ext || k == dot_ext))
            || (!lang.is_empty() && k == lang)
            || (!file_name.is_empty() && k == file_name)
        {
            return Some(value);
        }
    }
    None
}

pub(crate) fn file_ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn lang_alias_for_ext(ext: &str) -> &'static str {
    match ext {
        "rs" => "rust",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "py" | "pyi" => "python",
        "go" => "go",
        "json" => "json",
        "jsonc" => "jsonc",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "css" => "css",
        "scss" => "scss",
        "html" | "htm" => "html",
        _ => "",
    }
}

pub(crate) fn tool_name_from_command(cmd: &str) -> String {
    Path::new(cmd)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(cmd)
        .to_string()
}

/// Walks up from `start_dir` (stopping at `stop_dir` if it is an ancestor) looking
/// for any file in `markers`.
pub(crate) fn find_ancestor_with_any(
    start_dir: &Path,
    stop_dir: Option<&Path>,
    markers: &[&str],
) -> Option<PathBuf> {
    let mut cur = Some(start_dir);
    while let Some(dir) = cur {
        if markers.iter().any(|m| dir.join(m).is_file()) {
            return Some(dir.to_path_buf());
        }
        if stop_dir.is_some_and(|stop| stop == dir) {
            break;
        }
        cur = dir.parent();
    }
    None
}

pub(crate) fn system_path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default()
}

/// Resolves a binary name:
/// 1. If `command` contains a path separator, checks it directly.
/// 2. Walks up from `start_dir` to `stop_dir` checking `node_modules/.bin/<command>`.
/// 3. Falls back to `path_dirs`.
pub(crate) fn resolve_binary(
    command: &str,
    start_dir: &Path,
    stop_dir: Option<&Path>,
    path_dirs: &[PathBuf],
) -> Option<PathBuf> {
    let cmd_path = Path::new(command);
    if cmd_path.components().count() > 1 {
        return cmd_path.is_file().then(|| cmd_path.to_path_buf());
    }

    // Check `node_modules/.bin/` walking upward.
    let mut cur = Some(start_dir);
    while let Some(dir) = cur {
        let bin_dir = dir.join("node_modules").join(".bin");
        if let Some(found) = find_executable_in_dir(&bin_dir, command) {
            return Some(found);
        }
        if stop_dir.is_some_and(|stop| stop == dir) {
            break;
        }
        cur = dir.parent();
    }

    // Check xlr8-managed extensions (`<data_dir>/extensions/*/node_modules/.bin`, `bin`).
    for dir in crate::lsp::extensions::managed_bin_dirs() {
        if let Some(found) = find_executable_in_dir(&dir, command) {
            return Some(found);
        }
    }

    for dir in path_dirs {
        if let Some(found) = find_executable_in_dir(dir, command) {
            return Some(found);
        }
    }
    None
}

/// Resolves a Python tool (e.g. `ruff`) checking `.venv` first, then `PATH`.
pub(crate) fn resolve_python_binary(
    command: &str,
    start_dir: &Path,
    stop_dir: Option<&Path>,
    path_dirs: &[PathBuf],
) -> Option<PathBuf> {
    let mut cur = Some(start_dir);
    while let Some(dir) = cur {
        for venv in [".venv", "venv"] {
            #[cfg(windows)]
            let bin_dir = dir.join(venv).join("Scripts");
            #[cfg(not(windows))]
            let bin_dir = dir.join(venv).join("bin");
            if let Some(found) = find_executable_in_dir(&bin_dir, command) {
                return Some(found);
            }
        }
        if stop_dir.is_some_and(|stop| stop == dir) {
            break;
        }
        cur = dir.parent();
    }

    // Check xlr8-managed extensions (`<data_dir>/extensions/*/node_modules/.bin`, `bin`).
    for dir in crate::lsp::extensions::managed_bin_dirs() {
        if let Some(found) = find_executable_in_dir(&dir, command) {
            return Some(found);
        }
    }

    for dir in path_dirs {
        if let Some(found) = find_executable_in_dir(dir, command) {
            return Some(found);
        }
    }
    None
}

fn find_executable_in_dir(dir: &Path, name: &str) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    #[cfg(windows)]
    {
        // Prefer .cmd/.exe/.bat on Windows (node_modules/.bin shims use .cmd).
        let has_ext = Path::new(name).extension().is_some();
        if has_ext {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        } else {
            for ext in ["exe", "cmd", "bat"] {
                let p = dir.join(format!("{name}.{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
            let exact = dir.join(name);
            if exact.is_file() {
                return Some(exact);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        let p = dir.join(name);
        if p.is_file() { Some(p) } else { None }
    }
}

// ---------------------------------------------------------------------------
// Output parsers
// ---------------------------------------------------------------------------

/// Parses CLI linter output into unified [`Diagnostic`] records.
#[allow(clippy::too_many_arguments)]
pub fn parse_output(
    format: LinterOutputFormat,
    tool: &str,
    stdout: &str,
    stderr: &str,
    target_file: &Path,
    cwd: &Path,
    file_text: Option<&str>,
    pattern: Option<&str>,
) -> Vec<Diagnostic> {
    let mut diags = match format {
        LinterOutputFormat::Biome => parse_biome(tool, stdout, target_file, cwd, file_text),
        LinterOutputFormat::Eslint => parse_eslint(tool, stdout, target_file, cwd),
        LinterOutputFormat::Ruff => parse_ruff(tool, stdout, target_file, cwd),
        LinterOutputFormat::Cargo => parse_cargo(tool, stdout, target_file, cwd),
        LinterOutputFormat::Tsc => parse_tsc(tool, stdout, stderr, target_file, cwd),
        LinterOutputFormat::Regex => parse_regex(tool, stdout, stderr, pattern),
    };
    diags.truncate(MAX_CLI_DIAGNOSTICS);
    diags.sort_by_key(|d| (d.severity, d.start_line, d.start_col));
    diags
}

/// Parses `biome lint --reporter=json` output.
fn parse_biome(
    tool: &str,
    stdout: &str,
    target_file: &Path,
    cwd: &Path,
    file_text: Option<&str>,
) -> Vec<Diagnostic> {
    let Some(json_slice) = extract_json_object(stdout) else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<serde_json::Value>(json_slice) else {
        return Vec::new();
    };
    let Some(items) = root.get("diagnostics").and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in items {
        let loc = item.get("location");
        if let Some(file_str) = loc
            .and_then(|l| l.get("path"))
            .and_then(|p| p.get("file"))
            .and_then(|f| f.as_str())
            && !paths_match(file_str, cwd, target_file)
        {
            continue;
        }

        let severity = match item
            .get("severity")
            .and_then(|s| s.as_str())
            .unwrap_or("error")
        {
            "error" | "fatal" => Severity::Error,
            "warning" => Severity::Warning,
            _ => Severity::Info,
        };

        let message = item
            .get("description")
            .and_then(|d| d.as_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                item.get("message").and_then(|m| m.as_array()).map(|parts| {
                    parts
                        .iter()
                        .filter_map(|p| p.get("content").and_then(|c| c.as_str()))
                        .collect::<String>()
                })
            })
            .unwrap_or_else(|| "Biome diagnostic".to_string());

        let code = item
            .get("category")
            .and_then(|c| c.as_str())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        let src_text = loc
            .and_then(|l| l.get("sourceCode"))
            .and_then(|s| s.as_str())
            .or(file_text);

        let (start_line, start_col, end_line, end_col) = loc
            .and_then(|l| l.get("span"))
            .and_then(|s| s.as_array())
            .and_then(|arr| {
                let start = arr.first()?.as_u64()? as usize;
                let end = arr.get(1)?.as_u64()? as usize;
                src_text.map(|t| byte_span_to_line_col(t, start, end))
            })
            .unwrap_or((0, 0, 0, 1));

        out.push(Diagnostic {
            severity,
            start_line,
            start_col,
            end_line,
            end_col,
            message,
            code,
            source: DiagnosticSource::Cli(tool.to_string()),
        });
    }
    out
}

/// Parses `eslint --format json` output.
fn parse_eslint(tool: &str, stdout: &str, target_file: &Path, cwd: &Path) -> Vec<Diagnostic> {
    let Some(json_slice) = extract_json_array(stdout) else {
        return Vec::new();
    };
    let Ok(files) = serde_json::from_str::<Vec<serde_json::Value>>(json_slice) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for entry in files {
        if let Some(fp) = entry.get("filePath").and_then(|v| v.as_str())
            && !paths_match(fp, cwd, target_file)
        {
            continue;
        }
        let Some(messages) = entry.get("messages").and_then(|v| v.as_array()) else {
            continue;
        };
        for msg in messages {
            let severity = match msg.get("severity").and_then(|v| v.as_u64()).unwrap_or(2) {
                2 => Severity::Error,
                1 => Severity::Warning,
                _ => Severity::Info,
            };
            let start_line = msg
                .get("line")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .saturating_sub(1) as u32;
            let start_col = msg
                .get("column")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .saturating_sub(1) as u32;
            let end_line = msg
                .get("endLine")
                .and_then(|v| v.as_u64())
                .map(|l| l.saturating_sub(1) as u32)
                .unwrap_or(start_line);
            let mut end_col = msg
                .get("endColumn")
                .and_then(|v| v.as_u64())
                .map(|c| c.saturating_sub(1) as u32)
                .unwrap_or(start_col + 1);
            if end_line == start_line && end_col <= start_col {
                end_col = start_col + 1;
            }
            let message = msg
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("ESLint diagnostic")
                .to_string();
            let code = msg
                .get("ruleId")
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned);

            out.push(Diagnostic {
                severity,
                start_line,
                start_col,
                end_line,
                end_col,
                message,
                code,
                source: DiagnosticSource::Cli(tool.to_string()),
            });
        }
    }
    out
}

/// Parses `ruff check --output-format json` output.
fn parse_ruff(tool: &str, stdout: &str, target_file: &Path, cwd: &Path) -> Vec<Diagnostic> {
    let Some(json_slice) = extract_json_array(stdout) else {
        return Vec::new();
    };
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(json_slice) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in items {
        if let Some(filename) = item.get("filename").and_then(|v| v.as_str())
            && !paths_match(filename, cwd, target_file)
        {
            continue;
        }
        let code = item
            .get("code")
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let severity = match code.as_deref() {
            None | Some("E999") | Some("invalid-syntax") => Severity::Error,
            _ => Severity::Warning,
        };
        let loc = item.get("location");
        let end_loc = item.get("end_location");
        let start_line = loc
            .and_then(|l| l.get("row"))
            .and_then(|v| v.as_u64())
            .unwrap_or(1)
            .saturating_sub(1) as u32;
        let start_col = loc
            .and_then(|l| l.get("column"))
            .and_then(|v| v.as_u64())
            .unwrap_or(1)
            .saturating_sub(1) as u32;
        let end_line = end_loc
            .and_then(|l| l.get("row"))
            .and_then(|v| v.as_u64())
            .map(|r| r.saturating_sub(1) as u32)
            .unwrap_or(start_line);
        let mut end_col = end_loc
            .and_then(|l| l.get("column"))
            .and_then(|v| v.as_u64())
            .map(|c| c.saturating_sub(1) as u32)
            .unwrap_or(start_col + 1);
        if end_line == start_line && end_col <= start_col {
            end_col = start_col + 1;
        }
        let message = item
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Ruff diagnostic")
            .to_string();

        out.push(Diagnostic {
            severity,
            start_line,
            start_col,
            end_line,
            end_col,
            message,
            code,
            source: DiagnosticSource::Cli(tool.to_string()),
        });
    }
    out
}

/// Parses `cargo check --message-format=json` (and `cargo clippy --message-format=json`).
fn parse_cargo(tool: &str, stdout: &str, target_file: &Path, cwd: &Path) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(obj) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if obj.get("reason").and_then(|v| v.as_str()) != Some("compiler-message") {
            continue;
        }
        let Some(msg) = obj.get("message") else {
            continue;
        };
        let level = msg.get("level").and_then(|v| v.as_str()).unwrap_or("");
        let severity = match level {
            "error" | "error: internal compiler error" => Severity::Error,
            "warning" => Severity::Warning,
            "note" | "help" => Severity::Info,
            _ => continue,
        };
        let Some(spans) = msg.get("spans").and_then(|v| v.as_array()) else {
            continue;
        };
        let span = spans
            .iter()
            .find(|s| {
                s.get("is_primary").and_then(|v| v.as_bool()) == Some(true)
                    && s.get("file_name")
                        .and_then(|v| v.as_str())
                        .is_some_and(|f| paths_match(f, cwd, target_file))
            })
            .or_else(|| {
                spans.iter().find(|s| {
                    s.get("file_name")
                        .and_then(|v| v.as_str())
                        .is_some_and(|f| paths_match(f, cwd, target_file))
                })
            });
        let Some(span) = span else {
            continue;
        };

        let start_line = span
            .get("line_start")
            .and_then(|v| v.as_u64())
            .unwrap_or(1)
            .saturating_sub(1) as u32;
        let start_col = span
            .get("column_start")
            .and_then(|v| v.as_u64())
            .unwrap_or(1)
            .saturating_sub(1) as u32;
        let end_line = span
            .get("line_end")
            .and_then(|v| v.as_u64())
            .map(|l| l.saturating_sub(1) as u32)
            .unwrap_or(start_line);
        let mut end_col = span
            .get("column_end")
            .and_then(|v| v.as_u64())
            .map(|c| c.saturating_sub(1) as u32)
            .unwrap_or(start_col + 1);
        if end_line == start_line && end_col <= start_col {
            end_col = start_col + 1;
        }
        let message = msg
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Cargo diagnostic")
            .to_string();
        let code = msg
            .get("code")
            .and_then(|c| c.get("code"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);

        out.push(Diagnostic {
            severity,
            start_line,
            start_col,
            end_line,
            end_col,
            message,
            code,
            source: DiagnosticSource::Cli(tool.to_string()),
        });
    }
    out
}

/// Parses `tsc --noEmit --pretty false` output:
/// `path/to/file.ts(12,5): error TS2322: Type 'string' is not assignable to type 'number'.`
fn parse_tsc(
    tool: &str,
    stdout: &str,
    stderr: &str,
    target_file: &Path,
    cwd: &Path,
) -> Vec<Diagnostic> {
    let re = Regex::new(
        r"^(?P<file>.+?)\((?P<line>\d+),(?P<col>\d+)\):\s+(?P<severity>error|warning|message)\s+(?P<code>TS\d+):\s+(?P<message>.+)$",
    )
    // A fixed pattern, which the tests compile.
    .expect("valid tsc regex");

    let mut out = Vec::new();
    for line in stdout.lines().chain(stderr.lines()) {
        let trimmed = line.trim();
        let Some(caps) = re.captures(trimmed) else {
            continue;
        };
        let file_str = &caps["file"];
        if !paths_match(file_str, cwd, target_file) {
            continue;
        }
        let start_line = caps["line"].parse::<u32>().unwrap_or(1).saturating_sub(1);
        let start_col = caps["col"].parse::<u32>().unwrap_or(1).saturating_sub(1);
        let severity = match &caps["severity"] {
            "error" => Severity::Error,
            "warning" => Severity::Warning,
            _ => Severity::Info,
        };
        out.push(Diagnostic {
            severity,
            start_line,
            start_col,
            end_line: start_line,
            end_col: start_col + 1,
            message: caps["message"].to_string(),
            code: Some(caps["code"].to_string()),
            source: DiagnosticSource::Cli(tool.to_string()),
        });
    }
    out
}

/// Parses custom regex linter output with named capture groups:
/// `line`, `col`, `severity`, `message`, `code`.
fn parse_regex(tool: &str, stdout: &str, stderr: &str, pattern: Option<&str>) -> Vec<Diagnostic> {
    let Some(pat) = pattern.filter(|p| !p.trim().is_empty()) else {
        return Vec::new();
    };
    let Ok(re) = Regex::new(pat) else {
        log::warn!("lint: invalid custom regex pattern for {tool}: {pat}");
        return Vec::new();
    };

    let mut out = Vec::new();
    for raw_line in stdout.lines().chain(stderr.lines()) {
        let Some(caps) = re.captures(raw_line) else {
            continue;
        };
        let Some(line_num) = caps
            .name("line")
            .and_then(|m| m.as_str().parse::<u32>().ok())
        else {
            continue;
        };
        let start_line = line_num.saturating_sub(1);
        let start_col = caps
            .name("col")
            .and_then(|m| m.as_str().parse::<u32>().ok())
            .unwrap_or(1)
            .saturating_sub(1);
        let severity = match caps
            .name("severity")
            .map(|m| m.as_str().to_ascii_lowercase())
            .as_deref()
        {
            Some(s) if s.starts_with("warn") => Severity::Warning,
            Some(s) if s.starts_with("info") || s.starts_with("note") || s.starts_with("hint") => {
                Severity::Info
            }
            _ => Severity::Error,
        };
        let message = caps
            .name("message")
            .map(|m| m.as_str().trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| raw_line.trim().to_string());
        let code = caps
            .name("code")
            .map(|m| m.as_str().trim().to_string())
            .filter(|s| !s.is_empty());

        out.push(Diagnostic {
            severity,
            start_line,
            start_col,
            end_line: start_line,
            end_col: start_col + 1,
            message,
            code,
            source: DiagnosticSource::Cli(tool.to_string()),
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn extract_json_object(s: &str) -> Option<&str> {
    let start = s.find('{')?;
    let end = s.rfind('}')?;
    (end >= start).then(|| &s[start..=end])
}

fn extract_json_array(s: &str) -> Option<&str> {
    let start = s.find('[')?;
    let end = s.rfind(']')?;
    (end >= start).then(|| &s[start..=end])
}

fn byte_span_to_line_col(text: &str, start: usize, end: usize) -> (u32, u32, u32, u32) {
    let clamped_start = start.min(text.len());
    let clamped_end = end.max(clamped_start).min(text.len());
    let (sl, sc) = byte_offset_to_line_col(text, clamped_start);
    let (el, mut ec) = byte_offset_to_line_col(text, clamped_end);
    if el == sl && ec <= sc {
        ec = sc + 1;
    }
    (sl, sc, el, ec)
}

fn byte_offset_to_line_col(text: &str, byte_offset: usize) -> (u32, u32) {
    let mut line: u32 = 0;
    let mut col: u32 = 0;
    for (idx, ch) in text.char_indices() {
        if idx >= byte_offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// Compares a linter-reported path (relative to `cwd` or absolute) against `target_file`.
fn paths_match(candidate: &str, cwd: &Path, target_file: &Path) -> bool {
    let cand_path = Path::new(candidate);
    let resolved = if cand_path.is_absolute() {
        normalize_path(cand_path)
    } else {
        normalize_path(&cwd.join(cand_path))
    };
    let target = normalize_path(target_file);
    #[cfg(windows)]
    {
        resolved
            .to_string_lossy()
            .eq_ignore_ascii_case(&target.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        resolved == target
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("xlr8-lint-cli-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn create_fake_bin(dir: &Path, name: &str) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        #[cfg(windows)]
        let file = dir.join(format!("{name}.cmd"));
        #[cfg(not(windows))]
        let file = dir.join(name);
        fs::write(&file, "").unwrap();
        file
    }

    #[test]
    fn detect_prefers_local_node_modules_bin_over_path() {
        let root = temp_dir("biome-local");
        let global_bin = temp_dir("biome-global");
        fs::write(root.join("biome.json"), "{}").unwrap();
        let src_dir = root.join("src");
        fs::create_dir_all(&src_dir).unwrap();
        let file = src_dir.join("app.ts");
        fs::write(&file, "const x = 1;\n").unwrap();

        let local_biome = create_fake_bin(&root.join("node_modules").join(".bin"), "biome");
        let _global_biome = create_fake_bin(&global_bin, "biome");

        let resolved = detect_linter_with_path(
            &file,
            Some(&root),
            &BTreeMap::new(),
            std::slice::from_ref(&global_bin),
        )
        .expect("biome should be detected");
        assert_eq!(resolved.tool, "biome");
        assert_eq!(resolved.program, local_biome);
        assert_eq!(resolved.format, LinterOutputFormat::Biome);

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&global_bin);
    }

    #[test]
    fn detect_custom_override_and_disabled() {
        let root = temp_dir("custom");
        let bin = temp_dir("custom-bin");
        let file = root.join("lib.rs");
        fs::write(&file, "fn main() {}\n").unwrap();
        let clippy = create_fake_bin(&bin, "cargo");

        let mut overrides = BTreeMap::new();
        overrides.insert(
            "rs".to_string(),
            CustomLinterConfig {
                command: "cargo".to_string(),
                args: vec![
                    "clippy".to_string(),
                    "--message-format=json".to_string(),
                    "{file}".to_string(),
                ],
                format: LinterOutputFormat::Cargo,
                pattern: None,
                disabled: false,
            },
        );

        let resolved =
            detect_linter_with_path(&file, Some(&root), &overrides, std::slice::from_ref(&bin))
                .unwrap();
        assert_eq!(resolved.program, clippy);
        assert_eq!(resolved.args[0], "clippy");
        assert_eq!(resolved.args[2], file.to_string_lossy());

        overrides.get_mut("rs").unwrap().disabled = true;
        assert!(
            detect_linter_with_path(&file, Some(&root), &overrides, std::slice::from_ref(&bin))
                .is_none()
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&bin);
    }

    #[test]
    fn parse_biome_json_fixture() {
        let cwd = PathBuf::from("/repo");
        let target = cwd.join("src/index.ts");
        let source = "const a = 1;\nif (a == 2) {}\n";
        let fixture = r#"{
          "diagnostics": [
            {
              "category": "lint/suspicious/noDoubleEquals",
              "severity": "error",
              "description": "Use === instead of ==",
              "location": {
                "path": { "file": "src/index.ts" },
                "span": [19, 21],
                "sourceCode": "const a = 1;\nif (a == 2) {}\n"
              }
            }
          ]
        }"#;

        let diags = parse_output(
            LinterOutputFormat::Biome,
            "biome",
            fixture,
            "",
            &target,
            &cwd,
            Some(source),
            None,
        );
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Error);
        assert_eq!(diags[0].start_line, 1);
        assert_eq!(diags[0].start_col, 6);
        assert_eq!(diags[0].end_col, 8);
        assert_eq!(
            diags[0].code.as_deref(),
            Some("lint/suspicious/noDoubleEquals")
        );
        assert_eq!(diags[0].source, DiagnosticSource::Cli("biome".into()));
    }

    #[test]
    fn parse_eslint_json_fixture() {
        let cwd = PathBuf::from("/repo");
        let target = cwd.join("src/app.js");
        let fixture = r#"[
          {
            "filePath": "/repo/src/app.js",
            "messages": [
              {
                "ruleId": "no-unused-vars",
                "severity": 1,
                "message": "'x' is assigned a value but never used.",
                "line": 3,
                "column": 7,
                "endLine": 3,
                "endColumn": 8
              }
            ]
          }
        ]"#;

        let diags = parse_output(
            LinterOutputFormat::Eslint,
            "eslint",
            fixture,
            "",
            &target,
            &cwd,
            None,
            None,
        );
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Warning);
        assert_eq!(diags[0].start_line, 2);
        assert_eq!(diags[0].start_col, 6);
        assert_eq!(diags[0].end_col, 7);
        assert_eq!(diags[0].code.as_deref(), Some("no-unused-vars"));
    }

    #[test]
    fn parse_ruff_json_fixture() {
        let cwd = PathBuf::from("/repo");
        let target = cwd.join("app.py");
        let fixture = r#"[
          {
            "code": "F401",
            "filename": "/repo/app.py",
            "location": { "row": 1, "column": 8 },
            "end_location": { "row": 1, "column": 10 },
            "message": "`os` imported but unused"
          }
        ]"#;

        let diags = parse_output(
            LinterOutputFormat::Ruff,
            "ruff",
            fixture,
            "",
            &target,
            &cwd,
            None,
            None,
        );
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Warning);
        assert_eq!(diags[0].start_line, 0);
        assert_eq!(diags[0].start_col, 7);
        assert_eq!(diags[0].end_col, 9);
        assert_eq!(diags[0].code.as_deref(), Some("F401"));
    }

    #[test]
    fn parse_cargo_json_fixture_filters_by_file() {
        let cwd = PathBuf::from("/repo");
        let target = cwd.join("src/main.rs");
        let fixture = concat!(
            r#"{"reason":"compiler-message","message":{"message":"mismatched types","code":{"code":"E0308"},"level":"error","spans":[{"file_name":"src/main.rs","line_start":10,"line_end":10,"column_start":13,"column_end":18,"is_primary":true}]}}"#,
            "\n",
            r#"{"reason":"compiler-message","message":{"message":"unused","code":{"code":"unused_variables"},"level":"warning","spans":[{"file_name":"src/other.rs","line_start":2,"line_end":2,"column_start":5,"column_end":6,"is_primary":true}]}}"#,
            "\n"
        );

        let diags = parse_output(
            LinterOutputFormat::Cargo,
            "cargo",
            fixture,
            "",
            &target,
            &cwd,
            None,
            None,
        );
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Error);
        assert_eq!(diags[0].start_line, 9);
        assert_eq!(diags[0].start_col, 12);
        assert_eq!(diags[0].end_col, 17);
        assert_eq!(diags[0].code.as_deref(), Some("E0308"));
    }

    #[test]
    fn parse_tsc_output_fixture_filters_by_file() {
        let cwd = PathBuf::from("/repo");
        let target = cwd.join("src/app.ts");
        let fixture = concat!(
            "src/other.ts(4,1): error TS2304: Cannot find name 'foo'.\n",
            "src/app.ts(12,5): error TS2322: Type 'string' is not assignable to type 'number'.\n",
        );

        let diags = parse_output(
            LinterOutputFormat::Tsc,
            "tsc",
            fixture,
            "",
            &target,
            &cwd,
            None,
            None,
        );
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Error);
        assert_eq!(diags[0].start_line, 11);
        assert_eq!(diags[0].start_col, 4);
        assert_eq!(diags[0].code.as_deref(), Some("TS2322"));
    }

    #[test]
    fn parse_custom_regex_fixture() {
        let cwd = PathBuf::from("/repo");
        let target = cwd.join("script.sh");
        let stdout = "script.sh:7:3: warning [SC2086]: Double quote to prevent globbing.\n";
        let pattern = r"^[^:]+:(?P<line>\d+):(?P<col>\d+):\s+(?P<severity>\w+)\s+\[(?P<code>[^\]]+)\]:\s+(?P<message>.+)$";

        let diags = parse_output(
            LinterOutputFormat::Regex,
            "shellcheck",
            stdout,
            "",
            &target,
            &cwd,
            None,
            Some(pattern),
        );
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].severity, Severity::Warning);
        assert_eq!(diags[0].start_line, 6);
        assert_eq!(diags[0].start_col, 2);
        assert_eq!(diags[0].code.as_deref(), Some("SC2086"));
        assert_eq!(diags[0].message, "Double quote to prevent globbing.");
    }
}
