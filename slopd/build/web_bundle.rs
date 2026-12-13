//! Generate lookup entries for the optional release client bundle.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(super) fn generate() -> io::Result<()> {
    let out_dir = std::env::var_os("OUT_DIR")
        .ok_or_else(|| io::Error::other("Cargo did not provide OUT_DIR"))?;
    let path = PathBuf::from(out_dir).join("web_bundle.rs");
    let mut output = Vec::new();
    entries(&mut output)?;
    // Rewriting identical content would still bump the mtime that rustc's
    // dep-info records for this `include!`, and recompile the package.
    if std::fs::read(&path).ok().as_deref() != Some(output.as_slice()) {
        std::fs::write(&path, output)?;
    }
    Ok(())
}

fn entries(output: &mut Vec<u8>) -> io::Result<()> {
    writeln!(output, "static EMBEDDED: &[(&str, &[u8])] = &[")?;
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rerun-if-env-changed=SLOPWORLD_DIST");
        // Packaging names a freshly built bundle and must not ship without it;
        // other release builds embed web/dist when one has been built.
        let requested = std::env::var_os("SLOPWORLD_DIST").map(PathBuf::from);
        let bundle = requested
            .clone()
            .unwrap_or_else(|| PathBuf::from("../web/dist"));
        println!("cargo:rerun-if-changed={}", bundle.display());
        let present = bundle.join("index.html").is_file();
        if requested.is_some() && !present {
            return Err(io::Error::other(format!(
                "SLOPWORLD_DIST has no index.html: {}",
                bundle.display()
            )));
        }
        if present {
            // web/dist may be older than the sources or hold stale hashed assets.
            if requested.is_none() {
                println!(
                    "cargo:warning=embedding the existing web/dist; set SLOPWORLD_DIST to a fresh `just client-bundle` output to embed the current client"
                );
            }
            let bundle = bundle.canonicalize()?;
            write_entries(&bundle, &bundle, output)?;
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
