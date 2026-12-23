//! Links xlr8's grammars into the syntax set (SPEC 22) and embeds the xlr8
//! icon and version info in the Windows executable.

use std::io::Write;

use base64::Engine as _;
use flate2::Compression;
use flate2::write::{DeflateEncoder, GzEncoder};
use syntect::parsing::SyntaxDefinition;

/// xlr8's own grammars: what `two-face` does not ship.
const GRAMMARS: [&str; 3] = [
    "assets/syntaxes/Astro.sublime-syntax",
    "assets/syntaxes/MDX.sublime-syntax",
    "assets/syntaxes/Prisma.sublime-syntax",
];

/// `two-face`'s grammars plus [`GRAMMARS`], linked together so ours can
/// embed theirs, compressed with `flate2` into `OUT_DIR/syntaxes.bin`.
fn dump_syntaxes() -> Result<(), Box<dyn std::error::Error>> {
    let mut builder = two_face::syntax::extra_newlines().into_builder();
    for path in GRAMMARS {
        println!("cargo:rerun-if-changed={path}");
        let text = std::fs::read_to_string(path)?;
        builder.add(SyntaxDefinition::load_from_str(&text, true, None)?);
    }
    let raw = syntect::dumps::dump_binary(&builder.build());
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR")?).join("syntaxes.bin");
    let file = std::fs::File::create(out)?;
    let mut encoder = DeflateEncoder::new(file, Compression::best());
    encoder.write_all(&raw)?;
    encoder.finish()?;
    Ok(())
}

/// Texts to embed compressed: `OUT_DIR/<name>.z` (`src/packed.rs`).
const TEXTS: [&str; 4] = [
    "assets/emoji.txt",
    "schemas/code-theme.schema.json",
    "schemas/config.schema.json",
    "schemas/theme.schema.json",
];

fn pack_texts() -> Result<(), Box<dyn std::error::Error>> {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR")?);
    for path in TEXTS {
        println!("cargo:rerun-if-changed={path}");
        let name = path.rsplit('/').next().unwrap_or(path);
        let file = std::fs::File::create(out.join(format!("{name}.z")))?;
        let mut encoder = DeflateEncoder::new(file, Compression::best());
        encoder.write_all(&std::fs::read(path)?)?;
        encoder.finish()?;
    }
    Ok(())
}

/// A shell script gzipped and in base64, for the remote command of an SSH
/// tab (SPEC 36). Comments, blank lines and indentation are dropped: the
/// command line has a limit.
fn pack_script(path: &str) -> Result<String, Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed={path}");
    let text = std::fs::read_to_string(path)?;
    let mut code = String::new();
    for line in text.lines().map(str::trim_start) {
        if !line.is_empty() && !line.starts_with('#') {
            code.push_str(line);
            code.push('\n');
        }
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(code.as_bytes())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(encoder.finish()?))
}

/// `OUT_DIR/ssh_scripts.rs`: the bash, zsh and fish scripts, packed.
fn pack_ssh_scripts() -> Result<(), Box<dyn std::error::Error>> {
    const DIR: &str = "assets/shell-integration";
    let mut source = format!(
        "pub const BASH: &str = \"{}\";\npub const FISH: &str = \"{}\";\n",
        pack_script(&format!("{DIR}/xlr8.bash"))?,
        pack_script(&format!("{DIR}/xlr8.fish"))?,
    );
    source.push_str("pub const ZSH: [(&str, &str); 4] = [\n");
    for name in [".zshenv", ".zprofile", ".zshrc", ".zlogin"] {
        let data = pack_script(&format!("{DIR}/zsh/{name}"))?;
        source.push_str(&format!("    (\"{name}\", \"{data}\"),\n"));
    }
    source.push_str("];\n");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR")?).join("ssh_scripts.rs");
    std::fs::write(out, source)?;
    Ok(())
}

fn main() {
    if let Err(err) = dump_syntaxes() {
        panic!("cannot build the syntax set: {err}");
    }
    if let Err(err) = pack_texts() {
        panic!("cannot pack the embedded texts: {err}");
    }
    if let Err(err) = pack_ssh_scripts() {
        panic!("cannot pack the SSH integration scripts: {err}");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=assets/logo/xlr8.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/logo/xlr8.ico");
        res.set(
            "FileDescription",
            "xlr8 — GPU-accelerated terminal emulator",
        );
        res.set("ProductName", "xlr8");
        res.set("OriginalFilename", "xlr8.exe");
        res.set("InternalName", "xlr8");
        res.set(
            "LegalCopyright",
            "Copyright (c) 2026 Angel DM (MIT License)",
        );
        res.set("CompanyName", "xlr8");
        if let Err(err) = res.compile() {
            // A missing resource compiler only loses the icon and version info.
            println!("cargo:warning=xlr8 Windows resources not embedded: {err}");
        }
    }
}
