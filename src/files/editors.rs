//! External editors (SPEC 13): which ones are installed, and the command
//! that opens a folder, a file or a file at a line in each.
//!
//! Detection (`editor-detect` thread, once per session or on «Rescan»)
//! looks in `PATH` (with `PATHEXT` on Windows) and in each editor's usual
//! install folders, in the order of [`SPECS`]: `"auto"` picks the first one
//! found. JetBrains IDEs come from their Toolbox scripts; each IDE found is
//! its own entry (`jetbrains:idea`, `jetbrains:rustrover`…).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::config::CustomEditor;

/// An editor xlr8 knows how to call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorSpec {
    /// `"vscode"`; JetBrains entries get `jetbrains:<script>`.
    pub id: &'static str,
    pub name: &'static str,
    /// Executable names looked up in `PATH` and in the usual folders, the
    /// preferred one first.
    pub path_names: &'static [&'static str],
    /// Arguments to open a file at a line, with `{path}` and `{line}`.
    pub line_args: &'static [&'static str],
    /// Runs in a terminal: opened in a new xlr8 tab.
    pub terminal: bool,
    /// Opens a folder (a project); text editors such as Notepad only
    /// open files.
    pub folders: bool,
}

/// Executable of Antigravity since it is called «Antigravity IDE».
const ANTIGRAVITY_IDE: &str = "antigravity-ide";

/// Every known editor, in `"auto"` order.
pub const SPECS: &[EditorSpec] = &[
    EditorSpec {
        id: "vscode",
        name: "VS Code",
        path_names: &["code"],
        line_args: &["-g", "{path}:{line}"],
        terminal: false,
        folders: true,
    },
    EditorSpec {
        id: "cursor",
        name: "Cursor",
        path_names: &["cursor"],
        line_args: &["-g", "{path}:{line}"],
        terminal: false,
        folders: true,
    },
    EditorSpec {
        id: "zed",
        name: "Zed",
        path_names: &["zed", "zeditor"],
        line_args: &["{path}:{line}"],
        terminal: false,
        folders: true,
    },
    EditorSpec {
        id: "sublime",
        name: "Sublime Text",
        path_names: &["subl"],
        line_args: &["{path}:{line}"],
        terminal: false,
        folders: true,
    },
    EditorSpec {
        id: "jetbrains",
        name: "JetBrains IDE",
        path_names: &[
            "idea",
            "rustrover",
            "webstorm",
            "pycharm",
            "goland",
            "clion",
        ],
        line_args: &["--line", "{line}", "{path}"],
        terminal: false,
        folders: true,
    },
    EditorSpec {
        id: "windsurf",
        name: "Windsurf",
        path_names: &["windsurf"],
        line_args: &["-g", "{path}:{line}"],
        terminal: false,
        folders: true,
    },
    EditorSpec {
        id: "antigravity",
        name: "Antigravity",
        path_names: &[ANTIGRAVITY_IDE, "antigravity"],
        line_args: &["-g", "{path}:{line}"],
        terminal: false,
        folders: true,
    },
    EditorSpec {
        id: "notepadpp",
        name: "Notepad++",
        path_names: &["notepad++"],
        line_args: &["-n{line}", "{path}"],
        terminal: false,
        folders: false,
    },
    EditorSpec {
        id: "kate",
        name: "Kate",
        path_names: &["kate"],
        line_args: &["--line", "{line}", "{path}"],
        terminal: false,
        folders: true,
    },
    EditorSpec {
        id: "gedit",
        name: "Text Editor",
        path_names: &["gnome-text-editor", "gedit"],
        line_args: &["+{line}", "{path}"],
        terminal: false,
        folders: false,
    },
    EditorSpec {
        id: "notepad",
        name: "Notepad",
        path_names: &["notepad"],
        line_args: &["{path}"],
        terminal: false,
        folders: false,
    },
    EditorSpec {
        id: "nvim",
        name: "Neovim",
        path_names: &["nvim"],
        line_args: &["+{line}", "{path}"],
        terminal: true,
        folders: true,
    },
    EditorSpec {
        id: "vim",
        name: "Vim",
        path_names: &["vim"],
        line_args: &["+{line}", "{path}"],
        terminal: true,
        folders: true,
    },
    EditorSpec {
        id: "helix",
        name: "Helix",
        path_names: &["hx"],
        line_args: &["{path}:{line}"],
        terminal: true,
        folders: true,
    },
];

/// An installed editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedEditor {
    pub id: String,
    pub name: String,
    pub program: PathBuf,
    pub terminal: bool,
    /// Can open a folder (see [`EditorSpec::folders`]).
    pub folders: bool,
}

/// What to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenTarget<'a> {
    Folder(&'a Path),
    File(&'a Path),
    FileAt(&'a Path, u32),
}

impl OpenTarget<'_> {
    pub fn path(&self) -> &Path {
        match *self {
            OpenTarget::Folder(p) | OpenTarget::File(p) | OpenTarget::FileAt(p, _) => p,
        }
    }

    /// The folder the editor starts in: the folder itself, or the file's.
    pub fn work_dir(&self) -> PathBuf {
        match *self {
            OpenTarget::Folder(p) => p.to_path_buf(),
            OpenTarget::File(p) | OpenTarget::FileAt(p, _) => p
                .parent()
                .map_or_else(|| p.to_path_buf(), Path::to_path_buf),
        }
    }
}

/// Display name of an editor id (`jetbrains:idea` → `IntelliJ IDEA`).
pub fn display_name(id: &str) -> String {
    if let Some(script) = id.strip_prefix("jetbrains:") {
        return jetbrains_name(script).to_owned();
    }
    match id {
        "auto" => "Auto".to_owned(),
        "custom" => "Custom".to_owned(),
        _ => SPECS
            .iter()
            .find(|s| s.id == id)
            .map_or_else(|| id.to_owned(), |s| s.name.to_owned()),
    }
}

fn jetbrains_name(script: &str) -> &'static str {
    match script {
        "idea" => "IntelliJ IDEA",
        "rustrover" => "RustRover",
        "webstorm" => "WebStorm",
        "pycharm" => "PyCharm",
        "goland" => "GoLand",
        "clion" => "CLion",
        _ => "JetBrains IDE",
    }
}

/// The installed editors of this machine (blocking: run it off the UI
/// thread).
pub fn detect() -> Vec<DetectedEditor> {
    let env = |name: &str| std::env::var_os(name);
    detect_with(&env, dirs::home_dir().as_deref())
}

/// [`detect`] with the environment (`PATH`, `PATHEXT`, `LOCALAPPDATA`,
/// `ProgramFiles`) and the home folder given (tests use fake ones).
pub fn detect_with(
    env: &dyn Fn(&str) -> Option<OsString>,
    home: Option<&Path>,
) -> Vec<DetectedEditor> {
    let path_dirs: Vec<PathBuf> = env("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let exts = executable_exts(env);
    let mut found = Vec::new();
    for spec in SPECS {
        if spec.id == "jetbrains" {
            let toolbox = typical_dirs("jetbrains", env, home);
            for script in spec.path_names {
                let dirs = path_dirs.iter().chain(toolbox.iter());
                if let Some(program) = find_in(dirs, script, &exts) {
                    found.push(DetectedEditor {
                        id: format!("jetbrains:{script}"),
                        name: jetbrains_name(script).to_owned(),
                        program,
                        terminal: false,
                        folders: true,
                    });
                }
            }
            continue;
        }
        let mut usual = typical_files(spec.id, env, home);
        usual.retain(|f| is_executable(f));
        // Each name in `PATH` and then in its usual folder, before the next.
        let program = spec
            .path_names
            .iter()
            .find_map(|name| {
                find_in(path_dirs.iter(), name, &exts)
                    .or_else(|| usual.iter().find(|f| is_named(f, name)).cloned())
            })
            .or_else(|| usual.first().cloned());
        if let Some(program) = program {
            let name = if is_named(&program, ANTIGRAVITY_IDE) {
                "Antigravity IDE"
            } else {
                spec.name
            };
            found.push(DetectedEditor {
                id: spec.id.to_owned(),
                name: name.to_owned(),
                program,
                terminal: spec.terminal,
                folders: spec.folders,
            });
        }
    }
    found
}

/// Whether the executable is called `name`, whatever its extension.
fn is_named(program: &Path, name: &str) -> bool {
    program
        .file_stem()
        .is_some_and(|s| s.eq_ignore_ascii_case(name))
}

/// Executable suffixes tried after a bare name: `PATHEXT` on Windows
/// (`.COM;.EXE;.BAT;.CMD` when unset), none elsewhere.
fn executable_exts(env: &dyn Fn(&str) -> Option<OsString>) -> Vec<String> {
    if !cfg!(windows) {
        return vec![String::new()];
    }
    let pathext = env("PATHEXT")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_owned());
    let mut exts: Vec<String> = pathext
        .split(';')
        .filter(|e| !e.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    exts.insert(0, String::new());
    exts
}

fn find_in<'a>(
    dirs: impl Iterator<Item = &'a PathBuf>,
    name: &str,
    exts: &[String],
) -> Option<PathBuf> {
    for dir in dirs {
        for ext in exts {
            let candidate = dir.join(format!("{name}{ext}"));
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        // A bare name without an executable suffix is not runnable on
        // Windows (e.g. the `code` shell script next to `code.cmd`).
        path.extension().is_some_and(|e| {
            ["exe", "cmd", "bat", "com"]
                .iter()
                .any(|x| e.eq_ignore_ascii_case(x))
        })
    }
}

/// The usual install files of an editor on this OS.
fn typical_files(
    id: &str,
    env: &dyn Fn(&str) -> Option<OsString>,
    home: Option<&Path>,
) -> Vec<PathBuf> {
    let var = |name: &str| env(name).map(PathBuf::from);
    let home = |rel: &str| home.map(|h| h.join(rel));
    let mut out: Vec<Option<PathBuf>> = Vec::new();
    if cfg!(windows) {
        let local = var("LOCALAPPDATA");
        let program_files = var("ProgramFiles");
        match id {
            "vscode" => {
                out.push(local.map(|d| d.join(r"Programs\Microsoft VS Code\bin\code.cmd")));
                out.push(program_files.map(|d| d.join(r"Microsoft VS Code\bin\code.cmd")));
            }
            "cursor" => {
                out.push(local.map(|d| d.join(r"Programs\cursor\resources\app\bin\cursor.cmd")))
            }
            "zed" => out.push(local.map(|d| d.join(r"Programs\Zed\bin\zed.exe"))),
            "sublime" => out.push(program_files.map(|d| d.join(r"Sublime Text\subl.exe"))),
            "windsurf" => out.push(local.map(|d| d.join(r"Programs\Windsurf\bin\windsurf.cmd"))),
            "antigravity" => {
                let programs = local.map(|d| d.join("Programs"));
                out.push(
                    programs
                        .as_ref()
                        .map(|d| d.join(r"Antigravity IDE\bin\antigravity-ide.cmd")),
                );
                out.push(programs.map(|d| d.join(r"Antigravity\bin\antigravity.cmd")));
            }
            "notepadpp" => out.push(program_files.map(|d| d.join(r"Notepad++\notepad++.exe"))),
            "notepad" => out.push(var("SystemRoot").map(|d| d.join(r"System32\notepad.exe"))),
            _ => {}
        }
    } else if cfg!(target_os = "macos") {
        let app = |p: &str| Some(PathBuf::from(p));
        match id {
            "vscode" => out.push(app(
                "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code",
            )),
            "cursor" => out.push(app(
                "/Applications/Cursor.app/Contents/Resources/app/bin/cursor",
            )),
            "zed" => out.push(app("/Applications/Zed.app/Contents/MacOS/cli")),
            "sublime" => out.push(app(
                "/Applications/Sublime Text.app/Contents/SharedSupport/bin/subl",
            )),
            "windsurf" => out.push(app(
                "/Applications/Windsurf.app/Contents/Resources/app/bin/windsurf",
            )),
            "antigravity" => {
                out.push(app(
                    "/Applications/Antigravity IDE.app/Contents/Resources/app/bin/antigravity-ide",
                ));
                out.push(app(
                    "/Applications/Antigravity.app/Contents/Resources/app/bin/antigravity",
                ));
            }
            _ => {}
        }
    } else {
        match id {
            "vscode" => {
                out.push(Some(PathBuf::from("/usr/bin/code")));
                out.push(Some(PathBuf::from("/snap/bin/code")));
            }
            "cursor" => {
                out.push(Some(PathBuf::from("/usr/bin/cursor")));
                out.push(home("Applications/cursor.AppImage"));
            }
            "zed" => out.push(home(".local/bin/zed")),
            "sublime" => out.push(Some(PathBuf::from("/opt/sublime_text/sublime_text"))),
            _ => {}
        }
    }
    out.into_iter().flatten().collect()
}

/// Folders searched by name (JetBrains Toolbox scripts).
fn typical_dirs(
    id: &str,
    env: &dyn Fn(&str) -> Option<OsString>,
    home: Option<&Path>,
) -> Vec<PathBuf> {
    if id != "jetbrains" {
        return Vec::new();
    }
    let dir = if cfg!(windows) {
        env("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"JetBrains\Toolbox\scripts"))
    } else if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Application Support/JetBrains/Toolbox/scripts"))
    } else {
        home.map(|h| h.join(".local/share/JetBrains/Toolbox/scripts"))
    };
    dir.into_iter().collect()
}

/// The program and arguments that open `target` in `editor`: the line
/// arguments of [`SPECS`], or `{path}` alone for a folder or a file
/// without a line. Never through a shell.
pub fn command_for(editor: &DetectedEditor, target: OpenTarget<'_>) -> (PathBuf, Vec<OsString>) {
    let spec_id = editor.id.split(':').next().unwrap_or(&editor.id);
    let line_args = SPECS
        .iter()
        .find(|s| s.id == spec_id)
        .map_or(&["{path}"][..], |s| s.line_args);
    let args = match target {
        OpenTarget::FileAt(_, _) => fill(line_args, target),
        OpenTarget::Folder(_) | OpenTarget::File(_) => fill(&["{path}"], target),
    };
    (editor.program.clone(), args)
}

/// [`command_for`] for `external_editor.custom`.
pub fn command_for_custom(
    custom: &CustomEditor,
    target: OpenTarget<'_>,
) -> (PathBuf, Vec<OsString>) {
    let template = match target {
        OpenTarget::Folder(_) => &custom.args_folder,
        OpenTarget::File(_) => &custom.args_file,
        OpenTarget::FileAt(_, _) => &custom.args_line,
    };
    let template: Vec<&str> = template.iter().map(String::as_str).collect();
    (custom.program.clone(), fill(&template, target))
}

/// The process that starts an editor in `work_dir`, without a console.
pub fn process(program: &Path, args: &[OsString], work_dir: &Path) -> std::process::Command {
    use std::process::Stdio;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .current_dir(work_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Replaces `{path}` and `{line}` in each argument. An argument that is
/// exactly `{path}` keeps the path's raw OS bytes.
fn fill(template: &[&str], target: OpenTarget<'_>) -> Vec<OsString> {
    let path = target.path();
    let line = match target {
        OpenTarget::FileAt(_, line) => line.max(1).to_string(),
        _ => "1".to_owned(),
    };
    template
        .iter()
        .map(|arg| {
            if *arg == "{path}" {
                return path.as_os_str().to_os_string();
            }
            let text = arg
                .replace("{path}", &path.to_string_lossy())
                .replace("{line}", &line);
            OsStr::new(&text).to_os_string()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn editor(id: &str) -> DetectedEditor {
        DetectedEditor {
            id: id.to_owned(),
            name: display_name(id),
            program: PathBuf::from(format!("/bin/{id}")),
            terminal: false,
            folders: true,
        }
    }

    fn args(editor: &DetectedEditor, target: OpenTarget<'_>) -> Vec<String> {
        command_for(editor, target)
            .1
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn command_for_follows_the_table() {
        let file = Path::new("/w/src/main.rs");
        let folder = Path::new("/w");
        let cases: &[(&str, &[&str])] = &[
            ("vscode", &["-g", "/w/src/main.rs:12"]),
            ("cursor", &["-g", "/w/src/main.rs:12"]),
            ("zed", &["/w/src/main.rs:12"]),
            ("sublime", &["/w/src/main.rs:12"]),
            ("jetbrains:idea", &["--line", "12", "/w/src/main.rs"]),
            ("jetbrains:rustrover", &["--line", "12", "/w/src/main.rs"]),
            ("nvim", &["+12", "/w/src/main.rs"]),
            ("vim", &["+12", "/w/src/main.rs"]),
            ("helix", &["/w/src/main.rs:12"]),
        ];
        for (id, with_line) in cases {
            let e = editor(id);
            assert_eq!(args(&e, OpenTarget::FileAt(file, 12)), *with_line, "{id}");
            assert_eq!(args(&e, OpenTarget::File(file)), ["/w/src/main.rs"], "{id}");
            assert_eq!(args(&e, OpenTarget::Folder(folder)), ["/w"], "{id}");
            assert_eq!(command_for(&e, OpenTarget::Folder(folder)).0, e.program);
        }
    }

    #[test]
    fn custom_editor_uses_its_lists_without_a_shell() {
        let custom = CustomEditor {
            program: PathBuf::from("C:/Tools/My Editor/editor.exe"),
            args_folder: vec!["--folder".into(), "{path}".into()],
            args_file: vec!["{path}".into()],
            args_line: vec!["--goto".into(), "{path}:{line}".into()],
            terminal: false,
        };
        let file = Path::new("C:/w/a b/x \"q\".rs");
        let (program, a) = command_for_custom(&custom, OpenTarget::FileAt(file, 7));
        assert_eq!(program, custom.program);
        assert_eq!(
            a,
            [
                OsString::from("--goto"),
                OsString::from("C:/w/a b/x \"q\".rs:7")
            ]
        );
        let (_, a) = command_for_custom(&custom, OpenTarget::Folder(Path::new("C:/w")));
        assert_eq!(a, [OsString::from("--folder"), OsString::from("C:/w")]);
        let (_, a) = command_for_custom(&custom, OpenTarget::File(file));
        assert_eq!(a, [file.as_os_str().to_os_string()]);
    }

    #[test]
    fn names_of_ids() {
        assert_eq!(display_name("vscode"), "VS Code");
        assert_eq!(display_name("jetbrains:goland"), "GoLand");
        assert_eq!(display_name("auto"), "Auto");
        assert_eq!(display_name("mystery"), "mystery");
    }

    #[test]
    fn detection_reads_a_fake_path_in_table_order() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root =
            std::env::temp_dir().join(format!("xlr8-editors-{}-{nanos}", std::process::id()));
        let bin = root.join("bin");
        let toolbox_home = root.join("home");
        std::fs::create_dir_all(&bin).unwrap();
        let make = |dir: &Path, name: &str| {
            std::fs::create_dir_all(dir).unwrap();
            let file = dir.join(if cfg!(windows) {
                format!("{name}.cmd")
            } else {
                name.to_owned()
            });
            std::fs::write(&file, "").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            file
        };
        // Helix and Neovim in PATH; VS Code only in its usual folder; a
        // JetBrains Toolbox script.
        let hx = make(&bin, "hx");
        let nvim = make(&bin, "nvim");
        let local = root.join("local");
        let (code, toolbox_dir) = if cfg!(windows) {
            (
                make(&local.join(r"Programs\Microsoft VS Code\bin"), "code"),
                local.join(r"JetBrains\Toolbox\scripts"),
            )
        } else if cfg!(target_os = "macos") {
            (
                PathBuf::new(),
                toolbox_home.join("Library/Application Support/JetBrains/Toolbox/scripts"),
            )
        } else {
            (
                make(&toolbox_home.join(".local/bin"), "zed"),
                toolbox_home.join(".local/share/JetBrains/Toolbox/scripts"),
            )
        };
        let idea = make(&toolbox_dir, "idea");
        let vars: HashMap<&str, OsString> = HashMap::from([
            ("PATH", bin.clone().into_os_string()),
            ("PATHEXT", OsString::from(".COM;.EXE;.BAT;.CMD")),
            ("LOCALAPPDATA", local.clone().into_os_string()),
        ]);
        let env = |name: &str| vars.get(name).cloned();
        let found = detect_with(&env, Some(&toolbox_home));
        let ids: Vec<&str> = found.iter().map(|e| e.id.as_str()).collect();
        let first = if cfg!(windows) {
            Some("vscode")
        } else if cfg!(target_os = "macos") {
            None
        } else {
            Some("zed")
        };
        let mut expected: Vec<&str> = first.into_iter().collect();
        expected.extend(["jetbrains:idea", "nvim", "helix"]);
        assert_eq!(ids, expected);
        let program = |id: &str| found.iter().find(|e| e.id == id).map(|e| e.program.clone());
        assert_eq!(program("helix"), Some(hx));
        assert_eq!(program("nvim"), Some(nvim));
        assert_eq!(program("jetbrains:idea"), Some(idea));
        if let Some(first) = first {
            assert_eq!(program(first), Some(code));
        }
        assert!(
            found
                .iter()
                .find(|e| e.id == "nvim")
                .is_some_and(|e| e.terminal)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A new folder of its own in the temporary one.
    #[cfg(windows)]
    fn temp_root(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!("xlr8-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[cfg(windows)]
    #[test]
    fn antigravity_ide_is_found_first_and_keeps_the_id() {
        let root = temp_root("antigravity");
        let make = |rel: &str| {
            let file = root.join(rel);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, "").unwrap();
            file
        };
        let env = |name: &str| match name {
            "PATH" => Some(root.join("bin").into_os_string()),
            "LOCALAPPDATA" => Some(root.clone().into_os_string()),
            _ => None,
        };
        let found = || -> Vec<(String, String, PathBuf)> {
            detect_with(&env, None)
                .into_iter()
                .map(|e| (e.id, e.name, e.program))
                .collect()
        };
        let entry = |name: &str, program: &Path| {
            vec![(
                "antigravity".to_owned(),
                name.to_owned(),
                program.to_path_buf(),
            )]
        };
        let ide = make(r"Programs\Antigravity IDE\bin\antigravity-ide.cmd");
        assert_eq!(found(), entry("Antigravity IDE", &ide));
        // The old name, in `PATH`, does not go before the new one.
        let old = make(r"bin\antigravity.cmd");
        assert_eq!(found(), entry("Antigravity IDE", &ide));
        std::fs::remove_file(&ide).unwrap();
        assert_eq!(found(), entry("Antigravity", &old));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn an_editor_in_a_folder_with_spaces_gets_its_arguments() {
        let root = temp_root("spaces");
        let bin = root.join("Antigravity IDE").join("bin");
        let work = root.join("my project");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let program = bin.join("antigravity-ide.cmd");
        std::fs::write(
            &program,
            "@echo off\r\n(echo.%~1&echo.%~2)>\"%~dp0out.txt\"\r\n",
        )
        .unwrap();
        let editor = DetectedEditor {
            program,
            ..editor("antigravity")
        };
        let file = work.join("a file.rs");
        let run = |target: OpenTarget<'_>| -> Vec<String> {
            let (program, args) = command_for(&editor, target);
            let status = process(&program, &args, &target.work_dir())
                .status()
                .unwrap();
            assert!(status.success());
            std::fs::read_to_string(bin.join("out.txt"))
                .unwrap()
                .lines()
                .map(|l| l.trim().to_owned())
                .collect()
        };
        let path = |p: &Path| p.to_string_lossy().into_owned();
        assert_eq!(run(OpenTarget::Folder(&work))[0], path(&work));
        assert_eq!(run(OpenTarget::File(&file))[0], path(&file));
        assert_eq!(
            run(OpenTarget::FileAt(&file, 12)),
            ["-g".to_owned(), format!("{}:12", path(&file))]
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
