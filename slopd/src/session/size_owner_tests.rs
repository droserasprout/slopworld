use super::*;

#[test]
fn any_viewer_resizes_until_someone_types() {
    let owners = SizeOwners::default();
    let (desk, phone) = (ConnectionId::next(), ConnectionId::next());
    assert!(owners.may_resize("agent", desk));
    assert!(owners.may_resize("agent", phone));
}

#[test]
fn the_last_typist_owns_the_size_per_terminal() {
    let owners = SizeOwners::default();
    let (desk, phone) = (ConnectionId::next(), ConnectionId::next());
    owners.claim("agent", desk);
    assert!(owners.may_resize("agent", desk));
    assert!(!owners.may_resize("agent", phone));
    // Other terminals keep their own owners.
    assert!(owners.may_resize("shell", phone));
    owners.claim("agent", phone);
    assert!(!owners.may_resize("agent", desk));
    assert!(owners.may_resize("agent", phone));
}

#[test]
fn only_the_owner_releases_and_repeated_release_is_harmless() {
    let owners = SizeOwners::default();
    let (desk, phone) = (ConnectionId::next(), ConnectionId::next());
    owners.claim("agent", desk);
    owners.release("agent", phone);
    assert!(!owners.may_resize("agent", phone));
    owners.release("agent", desk);
    owners.release("agent", desk);
    assert!(owners.may_resize("agent", phone));
}

#[test]
fn a_closed_connection_releases_every_terminal_it_owned() {
    let owners = SizeOwners::default();
    let (desk, phone) = (ConnectionId::next(), ConnectionId::next());
    owners.claim("agent", desk);
    owners.claim("shell", desk);
    owners.claim("notes", phone);
    owners.release_all(desk);
    owners.release_all(desk);
    assert!(owners.may_resize("agent", phone));
    assert!(owners.may_resize("shell", phone));
    assert!(!owners.may_resize("notes", desk));
}
