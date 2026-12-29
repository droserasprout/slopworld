//! The PTY a control client runs on. `stream` owns the reader side.

use anyhow::Result;
use std::fs::File;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::fs::OpenOptionsExt;

/// Open a PTY pair of this size, master first.
///
/// Both ends are close-on-exec from the start, as `openpty` cannot do: another child spawned
/// meanwhile would keep the master for its whole life, or a slave that hides the client's exit.
/// The terminal is raw, so it does not echo our commands into the control stream.
pub(super) fn control_pty(cols: u16, rows: u16) -> Result<(File, File)> {
    use nix::fcntl::OFlag;
    use nix::sys::termios::{SetArg, cfmakeraw, tcgetattr, tcsetattr};
    let master = nix::pty::posix_openpt(OFlag::O_RDWR | OFlag::O_NOCTTY | OFlag::O_CLOEXEC)?;
    nix::pty::grantpt(&master)?;
    nix::pty::unlockpt(&master)?;
    // std opens files close-on-exec.
    let slave = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(nix::libc::O_NOCTTY)
        .open(nix::pty::ptsname_r(&master)?)?;
    let mut termios = tcgetattr(&slave)?;
    cfmakeraw(&mut termios);
    tcsetattr(&slave, SetArg::TCSANOW, &termios)?;
    let size = nix::libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCSWINSZ reads one `winsize`, which outlives the call.
    let sized = unsafe { nix::libc::ioctl(slave.as_raw_fd(), nix::libc::TIOCSWINSZ, &size) };
    nix::errno::Errno::result(sized)?;
    // SAFETY: `into_raw_fd` gives up the only owner of this descriptor.
    let master = unsafe { File::from_raw_fd(master.into_raw_fd()) };
    Ok((master, slave))
}

#[cfg(test)]
#[path = "pty_tests.rs"]
mod tests;
