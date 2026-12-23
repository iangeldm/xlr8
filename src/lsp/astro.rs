//! Dedicated Astro (`.astro`) LSP support: automatic `typescript.tsdk`
//! resolution and `initializationOptions` merging (SPEC 26).

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// Resolves the TypeScript SDK directory (`node_modules/typescript/lib`) needed
/// by `@astrojs/language-server` (`astro-ls`) for full frontmatter, `Astro.props`
/// and template type-checking.
///
/// Resolution order:
/// 1. Explicit override in `code_editor.lsp.servers.astro.initialization_options.typescript.tsdk`.
/// 2. Upward search from `file`'s folder through `root` for `node_modules/typescript/lib`.
/// 3. Common global npm/pnpm/yarn installation paths.
pub fn resolve_astro_tsdk(
    file: &Path,
    root: &Path,
    override_tsdk: Option<&str>,
) -> Option<PathBuf> {
    if let Some(manual) = override_tsdk.filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(manual);
        if p.is_dir() {
            return Some(p);
        }
    }

    // Walk upwards from the file's directory up to and including `root`.
    let mut cur = file.parent();
    while let Some(dir) = cur {
        let candidate = dir.join("node_modules").join("typescript").join("lib");
        if is_valid_tsdk(&candidate) {
            return Some(candidate);
        }
        if dir == root {
            break;
        }
        cur = dir.parent();
    }

    // Check `root` directly in case `file` was outside `root`.
    let root_candidate = root.join("node_modules").join("typescript").join("lib");
    if is_valid_tsdk(&root_candidate) {
        return Some(root_candidate);
    }

    // Check xlr8-managed extensions (`astro-lsp` / `typescript-lsp`) before global paths.
    for managed in super::extensions::managed_tsdk_candidates() {
        if is_valid_tsdk(&managed) {
            return Some(managed);
        }
    }

    // Fallback global TypeScript installations.
    global_tsdk_candidates()
        .into_iter()
        .find(|global| is_valid_tsdk(global))
}

fn is_valid_tsdk(dir: &Path) -> bool {
    dir.is_dir() && (dir.join("tsserver.js").is_file() || dir.join("tsserverlibrary.js").is_file())
}

fn global_tsdk_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            out.push(
                PathBuf::from(appdata)
                    .join("npm")
                    .join("node_modules")
                    .join("typescript")
                    .join("lib"),
            );
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            out.push(
                PathBuf::from(local)
                    .join("pnpm")
                    .join("global")
                    .join("5")
                    .join("node_modules")
                    .join("typescript")
                    .join("lib"),
            );
        }
    }
    #[cfg(not(windows))]
    {
        out.push(PathBuf::from("/usr/local/lib/node_modules/typescript/lib"));
        out.push(PathBuf::from("/usr/lib/node_modules/typescript/lib"));
        if let Some(home) = dirs::home_dir() {
            out.push(home.join(".npm-global/lib/node_modules/typescript/lib"));
            out.push(home.join(".local/share/pnpm/global/5/node_modules/typescript/lib"));
        }
    }
    out
}

/// Builds `initializationOptions` for `astro-ls`, automatically injecting
/// `typescript.tsdk` while preserving any other user-supplied options.
pub fn build_astro_init_options(file: &Path, root: &Path, user_init_opts: Option<&Value>) -> Value {
    let override_tsdk = user_init_opts
        .and_then(|v| v.get("typescript"))
        .and_then(|t| t.get("tsdk"))
        .and_then(Value::as_str);

    let mut root_obj = user_init_opts
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if let Some(tsdk_path) = resolve_astro_tsdk(file, root, override_tsdk) {
        let mut ts_obj = root_obj
            .get("typescript")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        ts_obj.insert(
            "tsdk".to_owned(),
            Value::String(tsdk_path.to_string_lossy().into_owned()),
        );
        root_obj.insert("typescript".to_owned(), Value::Object(ts_obj));
    } else if !root_obj.contains_key("typescript") {
        root_obj.insert("typescript".to_owned(), json!({}));
    }

    Value::Object(if root_obj.is_empty() {
        Map::new()
    } else {
        root_obj
    })
}

/// Builds `initializationOptions` for `typescript-language-server`, injecting
/// `tsserver.path` pointing to a valid `tsserver.js` (workspace, managed
/// extension, or global TypeScript 5/6) so projects without a hoisted
/// `node_modules/typescript` (e.g. pnpm workspaces or fresh clones) work out
/// of the box.
pub fn build_typescript_init_options(
    file: &Path,
    root: &Path,
    user_init_opts: Option<&Value>,
) -> Option<Value> {
    let user_tsserver_path = user_init_opts
        .and_then(|v| v.get("tsserver"))
        .and_then(|t| t.get("path"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());

    let mut root_obj = user_init_opts
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    if user_tsserver_path.is_none()
        && let Some(tsdk_dir) = resolve_astro_tsdk(file, root, None)
    {
        let tsserver_js = tsdk_dir.join("tsserver.js");
        if tsserver_js.is_file() {
            let mut tsserver_obj = root_obj
                .get("tsserver")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            tsserver_obj.insert(
                "path".to_owned(),
                Value::String(tsserver_js.to_string_lossy().into_owned()),
            );
            root_obj.insert("tsserver".to_owned(), Value::Object(tsserver_obj));
        }
    }

    if root_obj.is_empty() {
        None
    } else {
        Some(Value::Object(root_obj))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_project_local_tsdk_upwards_and_injects_init_options() {
        let tmp = std::env::temp_dir().join(format!("xlr8-astro-tsdk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let tsdk = tmp.join("node_modules").join("typescript").join("lib");
        let pages = tmp.join("src").join("pages");
        std::fs::create_dir_all(&tsdk).unwrap();
        std::fs::create_dir_all(&pages).unwrap();
        std::fs::write(tsdk.join("tsserverlibrary.js"), "// mock").unwrap();
        let file = pages.join("index.astro");

        let opts = build_astro_init_options(&file, &tmp, Some(&json!({ "customFlag": true })));
        assert_eq!(opts["customFlag"], true);
        assert_eq!(
            opts["typescript"]["tsdk"].as_str(),
            Some(tsdk.to_string_lossy().as_ref())
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    #[ignore = "fails until SPEC 40 step 5"]
    fn a_monorepo_uses_the_typescript_of_its_root() {
        let tmp = std::env::temp_dir().join(format!("xlr8-astro-mono-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let tsdk = tmp.join("node_modules").join("typescript").join("lib");
        let package = tmp.join("packages").join("web");
        std::fs::create_dir_all(&tsdk).unwrap();
        std::fs::create_dir_all(&package).unwrap();
        std::fs::create_dir_all(tmp.join(".git")).unwrap();
        std::fs::write(tsdk.join("tsserver.js"), "// mock").unwrap();
        let found = resolve_astro_tsdk(&package.join("a.astro"), &package, None);
        let _ = std::fs::remove_dir_all(&tmp);
        assert_eq!(found, Some(tsdk));
    }

    #[test]
    fn manual_tsdk_override_takes_priority() {
        let tmp = std::env::temp_dir().join(format!("xlr8-astro-ov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let manual = tmp.join("custom-ts-lib");
        std::fs::create_dir_all(&manual).unwrap();
        let user_opts = json!({ "typescript": { "tsdk": manual.to_string_lossy() } });
        let resolved = build_astro_init_options(&tmp.join("a.astro"), &tmp, Some(&user_opts));
        assert_eq!(
            resolved["typescript"]["tsdk"].as_str(),
            Some(manual.to_string_lossy().as_ref())
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
