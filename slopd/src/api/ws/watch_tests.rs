use super::*;

fn report(armed: &[&str], lost: &[&str]) -> Report {
    Report {
        armed: armed.iter().map(|path| (*path).to_owned()).collect(),
        lost: lost.iter().map(|path| (*path).to_owned()).collect(),
        ..Report::default()
    }
}

#[test]
fn a_watcher_that_ends_hands_back_every_path_still_armed_once() {
    let mut armed = Armed::default();
    armed.record(&report(&["/a", "/b"], &[]), &report(&["/repo"], &[]));
    armed.record(&report(&[], &["/a"]), &report(&[], &[]));
    let Some(Event::FilesChanged { files, checkouts }) = armed.withdraw() else {
        panic!("armed paths are withdrawn");
    };
    assert_eq!(files, report(&[], &["/b"]));
    assert_eq!(checkouts, report(&[], &["/repo"]));
    assert!(armed.withdraw().is_none());
}
