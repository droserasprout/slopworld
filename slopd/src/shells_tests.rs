use super::*;

#[test]
fn listed_shells_that_exist_are_named_once() {
    let text = "# comment\n/bin/bash\n/usr/bin/bash\n/usr/bin/fish\n\n/usr/bin/gone\nnologin\n";
    assert_eq!(
        Catalog::parse(text, |path| path != Path::new("/usr/bin/gone")).paths,
        [
            ("bash".to_owned(), "/bin/bash".to_owned()),
            ("fish".to_owned(), "/usr/bin/fish".to_owned())
        ]
        .into()
    );
}

#[test]
fn every_offered_shell_can_be_saved_and_run() {
    for name in list() {
        assert!(runs(&name), "{name}");
        let executable = command(&name).unwrap();
        assert!(Path::new(&executable).is_absolute(), "{name}");
    }
    assert!(!runs("python"));
    assert!(!runs("/etc/passwd"));
}
