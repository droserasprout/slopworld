use super::*;

#[test]
fn listed_shells_that_exist_are_named_once() {
    let text = "# comment\n/bin/bash\n/usr/bin/bash\n/usr/bin/fish\n\n/usr/bin/gone\nnologin\n";
    assert_eq!(
        parse(text, |path| path != "/usr/bin/gone"),
        ["bash", "fish"]
    );
}

#[test]
fn every_offered_shell_can_be_saved_and_run() {
    for name in list() {
        assert!(runs(&name), "{name}");
    }
    assert!(!runs("python"));
    assert!(!runs("/etc/passwd"));
}
