//! Core English-only language layout and staging admission contracts.
use super::*;
use std::{collections::BTreeMap, io::Read};
use zip::ZipArchive;

fn write(root: &Path, name: &str, data: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn contents(path: &Path) -> BTreeMap<String, String> {
    let mut archive = ZipArchive::new(File::open(path).unwrap()).unwrap();
    let mut entries = BTreeMap::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).unwrap();
        let mut data = String::new();
        file.read_to_string(&mut data).unwrap();
        entries.insert(file.name().to_owned(), data);
    }
    entries
}

#[test]
fn core_archive_keeps_only_english_language_data() {
    let temp = tempfile::tempdir().unwrap();
    let game = temp.path().join("game");
    let languages = game.join(LANGUAGES);
    let core = temp.path().join("Core.zip");
    write(&languages, "English/Keyed/base.xml", "fallback");
    write(&languages, "English/LanguageInfo.xml", "metadata");
    write(&languages, "French (Français).tar", "tar contents");
    write(&languages, "Custom/Keyed/strings.xml", "loose contents");
    write(&languages, "Readme.txt", "note");
    core_archive(&game, &core).unwrap();
    let base = contents(&core);
    assert_eq!(
        base.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "Data/Core/Languages/English/Keyed/base.xml",
            "Data/Core/Languages/English/LanguageInfo.xml",
            "Data/Core/Languages/Readme.txt",
        ]
    );
    assert!(!temp.path().join("locales").exists());
    write(&languages, "English/unsafe.DLL", "dll");
    assert!(core_archive(&game, &core).is_err());
}

#[test]
fn core_preview_keeps_its_native_path_and_serves_pixels_separately() {
    let temp = tempfile::tempdir().unwrap();
    write(temp.path(), "Data/Core/About/Preview.png", "pixels");
    let archive = temp.path().join("Core.zip");
    core_archive(temp.path(), &archive).unwrap();
    assert_eq!(contents(&archive)["Data/Core/About/Preview.png"], "");
    assert_eq!(
        fs::read(temp.path().join("core-preview.png")).unwrap(),
        b"pixels"
    );
}
