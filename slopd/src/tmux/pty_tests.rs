use super::*;
use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use nix::sys::termios::{LocalFlags, tcgetattr};

#[test]
fn children_inherit_neither_end_and_nothing_is_echoed() {
    let (master, slave) = control_pty(80, 24).unwrap();
    for end in [&master, &slave] {
        let flags = FdFlag::from_bits_retain(fcntl(end.as_raw_fd(), FcntlArg::F_GETFD).unwrap());
        assert!(flags.contains(FdFlag::FD_CLOEXEC));
    }
    let modes = tcgetattr(&slave).unwrap().local_flags;
    assert!(!modes.intersects(LocalFlags::ECHO | LocalFlags::ICANON));
}
