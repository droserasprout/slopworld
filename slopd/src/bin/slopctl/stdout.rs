//! Write command output to stdout and exit quietly when the reader goes away.
//!
//! `print!` panics on a broken pipe (`slopctl task list | head`). SIGPIPE stays
//! ignored rather than reset to its default, so `logs` still sees the broken
//! pipe and stops the process it follows.
//!
//! Text often comes from other parties, so `out!` and `outln!` escape what could steer the
//! reader's terminal. Only JSON, which has escapes of its own, is written as it is.

use std::fmt;
use std::io::{self, Write};

/// `print!` that exits quietly once stdout is closed.
macro_rules! out {
    ($($arg:tt)*) => {
        $crate::stdout::write(format_args!($($arg)*), false)
    };
}

/// `println!` that exits quietly once stdout is closed.
macro_rules! outln {
    () => {
        $crate::stdout::write(format_args!(""), true)
    };
    ($($arg:tt)*) => {
        $crate::stdout::write(format_args!($($arg)*), true)
    };
}

pub(crate) fn write(args: fmt::Arguments<'_>, newline: bool) {
    write_raw(&crate::format::terminal_safe(&args.to_string()), newline);
}

/// Write text that needs no escaping.
pub(crate) fn write_raw(text: &str, newline: bool) {
    let mut stdout = io::stdout().lock();
    let result = stdout.write_all(text.as_bytes()).and_then(|()| {
        if newline {
            stdout.write_all(b"\n")
        } else {
            Ok(())
        }
    });
    check(result);
}

/// Write styled text through anstream, which drops the styles when stdout is
/// not a terminal.
pub(crate) fn write_styled(text: &str) {
    let mut stdout = anstream::stdout().lock();
    check(stdout.write_all(text.as_bytes()));
}

fn check(result: io::Result<()>) {
    match result {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => std::process::exit(0),
        Err(error) => {
            eprintln!("slopctl: writing to stdout: {error}");
            std::process::exit(1)
        }
    }
}
