//! Links xlr8's grammars into the syntax set (SPEC 22) and embeds the xlr8
//! icon and version info in the Windows executable.

use std::io::Write;

use flate2::Compression;
use flate2::write::DeflateEncoder;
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

fn main() {
    if let Err(err) = dump_syntaxes() {
        panic!("cannot build the syntax set: {err}");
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
