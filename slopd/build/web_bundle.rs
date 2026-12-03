//! Generate lookup entries for the optional release client bundle.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(super) fn generate() -> io::Result<()> {
    let out_dir = std::env::var_os("OUT_DIR")
        .ok_or_else(|| io::Error::other("Cargo did not provide OUT_DIR"))?;
    let mut output = std::fs::File::create(PathBuf::from(out_dir).join("web_bundle.rs"))?;
    writeln!(output, "static EMBEDDED: &[(&str, &[u8])] = &[")?;
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rerun-if-env-changed=SLOPWEB_NEXT_DIST");
        let bundle = std::env::var_os("SLOPWEB_NEXT_DIST")
            .map_or_else(|| PathBuf::from("../slopweb-next/dist"), PathBuf::from);
        println!("cargo:rerun-if-changed={}", bundle.display());
        if bundle.join("index.html").is_file() {
            let bundle = bundle.canonicalize()?;
            write_entries(&bundle, &bundle, &mut output)?;
        }
    }
    writeln!(output, "];")
}

fn write_entries(root: &Path, dir: &Path, output: &mut impl Write) -> io::Result<()> {
    let mut entries = std::fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let kind = entry.file_type()?;
        if kind.is_dir() {
            write_entries(root, &path, output)?;
        } else if kind.is_file() {
            let relative = path.strip_prefix(root).map_err(io::Error::other)?;
            writeln!(
                output,
                "({:?}, include_bytes!({:?})),",
                relative.to_string_lossy(),
                path.to_string_lossy()
            )?;
        }
    }
    Ok(())
}
