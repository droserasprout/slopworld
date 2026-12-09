use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n rest";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0 rest";

fn fixture() -> (tempfile::TempDir, HostAvatar) {
    let root = tempfile::tempdir().unwrap();
    let avatar = HostAvatar::new(
        root.path().join("data"),
        root.path().join("home"),
        String::new(),
    );
    std::fs::create_dir_all(root.path().join("home")).unwrap();
    (root, avatar)
}

#[test]
fn sniffs_the_types_clients_render() {
    assert_eq!(sniff(PNG), Some("image/png"));
    assert_eq!(sniff(JPEG), Some("image/jpeg"));
    assert_eq!(sniff(b"GIF89a.."), Some("image/gif"));
    assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
    assert_eq!(sniff(b"<svg xmlns="), None);
    assert_eq!(sniff(b""), None);
}

#[test]
fn an_upload_overrides_the_system_picture_until_removed() {
    let (root, avatar) = fixture();
    assert_eq!(avatar.read(), None);
    let home = root.path().join("home");
    // .face.icon comes before .face; an unrecognised file is skipped.
    std::fs::write(home.join(".face.icon"), b"not an image").unwrap();
    std::fs::write(home.join(".face"), JPEG).unwrap();
    let system = avatar.read().unwrap();
    assert_eq!((system.mime, system.uploaded), ("image/jpeg", false));
    std::fs::write(home.join(".face.icon"), PNG).unwrap();
    assert_eq!(avatar.read().unwrap().mime, "image/png");

    avatar.save(JPEG).unwrap();
    let uploaded = avatar.read().unwrap();
    assert_eq!(
        (uploaded.mime, uploaded.uploaded, uploaded.data.as_slice()),
        ("image/jpeg", true, JPEG)
    );
    avatar.remove().unwrap();
    avatar.remove().unwrap();
    assert!(!avatar.read().unwrap().uploaded);
}

#[test]
fn refuses_what_it_could_not_show() {
    let (_root, avatar) = fixture();
    assert!(avatar.save(b"<svg/>").is_err());
    let mut huge = PNG.to_vec();
    huge.resize(MAX_BYTES + 1, 0);
    assert!(avatar.save(&huge).is_err());
    assert_eq!(avatar.read(), None);
}
