//! Stage Core data, shaders and the preview, keeping only the English language folder.
use super::files::{self, Inputs};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io,
    path::Path,
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const LANGUAGES: &str = "Data/Core/Languages/";
const ENGLISH: &str = "English/";

fn add_files(archive: &mut ZipWriter<File>, files: Inputs) -> Result<()> {
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);
    for (name, path) in files {
        archive.start_file(name, options)?;
        io::copy(&mut File::open(path)?, archive)?;
    }
    Ok(())
}

pub(in crate::launcher) fn core_archive(game: &Path, destination: &Path) -> Result<()> {
    let inputs = files::inputs(game, &["Data/Core", "Rendering/Shaders"])?;
    let mut base = Inputs::new();
    let mut shaders = Vec::new();
    for (name, path) in inputs {
        ensure!(
            !path.is_symlink()
                && !path
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("dll")),
            "Core-only staging rejects {}",
            path.display()
        );
        if name.starts_with("Data/Core/Shaders/") || name.starts_with("Rendering/Shaders/") {
            let file = destination.with_file_name("shaders").join(&name);
            fs::create_dir_all(file.parent().context("missing shader parent")?)?;
            shaders.push((name, fs::copy(path, file)?));
            continue;
        }
        // SlopWorld is English-only. Other folders and tars stay out of the browser
        // runtime, so Verse discovers no other language to select.
        if let Some(relative) = name.strip_prefix(LANGUAGES)
            && (relative.contains('/') || relative.ends_with(".tar"))
            && !(relative.starts_with(ENGLISH) || relative == "English.tar")
        {
            continue;
        }
        base.insert(name, path);
    }

    serde_json::to_writer(
        File::create(destination.with_file_name("shaders.json"))?,
        &shaders,
    )?;
    let mut archive = ZipWriter::new(File::create(destination)?);
    // Preserve the native path for discovery. The preview getter hydrates its
    // empty file on first display, before Verse caches the decoded texture.
    let preview = "Data/Core/About/Preview.png";
    if let Some(source) = base.remove(preview) {
        fs::copy(source, destination.with_file_name("core-preview.png"))?;
        archive.start_file(preview, SimpleFileOptions::default())?;
    }
    add_files(&mut archive, base)?;
    archive.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests;
