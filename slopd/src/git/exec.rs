//! Git children may inspect and change repositories but may not fork repository-selected
//! helpers.
//!
//! The daemon never installs these restrictions in a `pre_exec` hook: std forks instead of
//! using `posix_spawn` when a command has one, copying the page tables of the whole daemon
//! for every Git child. Each child is instead the daemon's own binary, spawned through
//! `/proc/self/exe` in a wrapper mode. A pre-main hook recognises that mode, applies the
//! restrictions to its own small process and execs the program, which inherits them.

use std::ffi::{CStr, OsStr};
use std::process::Command;

/// First argument of the wrapper mode. No daemon or test-harness flag matches it.
const MODE: &str = "--slopd-git-exec";
/// Ends the wrapper's own arguments; the program and its arguments follow.
const PROGRAM: &str = "--";

/// A restricted `program` that std can start with `posix_spawn`. Callers append its
/// arguments.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(crate) fn command(program: impl AsRef<OsStr>) -> Command {
    // The magic link names the running image, even after an upgrade replaced the file.
    let mut command = Command::new("/proc/self/exe");
    command.arg(MODE).arg(PROGRAM).arg(program);
    command
}

#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
pub(crate) fn command(program: impl AsRef<OsStr>) -> Command {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    // SAFETY: the callback only returns an error; the child never execs.
    unsafe {
        command.pre_exec(|| Err(std::io::Error::from_raw_os_error(nix::libc::ENOTSUP)));
    }
    command
}

/// Read the wrapper's arguments after [`MODE`]: the program and its arguments, `argv[0]`
/// first, looked up on `PATH`. `None` for anything [`command`] never builds.
fn program<'a>(args: &'a [&'a CStr]) -> Option<&'a [&'a CStr]> {
    let (first, program) = args.split_first()?;
    (first.to_bytes() == PROGRAM.as_bytes() && !program.is_empty()).then_some(program)
}

// glibc passes argc, argv and envp to `.init_array` functions, so the hook reads the
// arguments before std or the test harness start; tests exercise the daemon's own path.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[used]
#[unsafe(link_section = ".init_array")]
static WRAPPER: extern "C" fn(
    nix::libc::c_int,
    *const *const nix::libc::c_char,
    *const *const nix::libc::c_char,
) = wrapper;

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
extern "C" fn wrapper(
    argc: nix::libc::c_int,
    argv: *const *const nix::libc::c_char,
    _envp: *const *const nix::libc::c_char,
) {
    use nix::libc;

    let Ok(argc) = usize::try_from(argc) else {
        return;
    };
    if argv.is_null() {
        return;
    }
    // SAFETY: glibc passes `argc` valid pointers in `argv`.
    let pointers = unsafe { std::slice::from_raw_parts(argv, argc) };
    let args: Vec<&CStr> = pointers
        .iter()
        // SAFETY: each argument pointer is a NUL-terminated string that lives as long as the process.
        .map(|&arg| unsafe { CStr::from_ptr(arg) })
        .collect();
    let Some((mode, rest)) = args.get(1..).and_then(<[&CStr]>::split_first) else {
        return;
    };
    if mode.to_bytes() != MODE.as_bytes() {
        return;
    }
    let error = match program(rest) {
        Some(program) => exec(program),
        None => std::io::Error::new(std::io::ErrorKind::InvalidInput, "malformed arguments"),
    };
    let message = format!("slopd git exec: {error}\n");
    // SAFETY: writes an owned buffer to stderr; a short write only shortens the message.
    unsafe { libc::write(libc::STDERR_FILENO, message.as_ptr().cast(), message.len()) };
    // SAFETY: exits at once, without running exit handlers for an uninitialised daemon.
    unsafe { libc::_exit(127) }
}

/// Restrict this process, then replace it with the program. Returns only on failure.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn exec(program: &[&CStr]) -> std::io::Error {
    if let Err(error) = install() {
        return error;
    }
    let mut argv: Vec<*const nix::libc::c_char> = program.iter().map(|arg| arg.as_ptr()).collect();
    let file = argv.first().copied().unwrap_or(std::ptr::null());
    argv.push(std::ptr::null());
    // SAFETY: `file` and `argv` point to NUL-terminated strings (and a NULL-terminated
    // array) that outlive the call; `program` guarantees a program name.
    unsafe { nix::libc::execvp(file, argv.as_ptr()) };
    std::io::Error::last_os_error()
}

#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[expect(
    clippy::cast_possible_truncation,
    reason = "Linux BPF opcodes, syscall numbers and this fixed filter length fit their ABI fields on the supported architectures"
)]
fn install() -> std::io::Result<()> {
    use nix::libc;

    const fn stmt(code: u32, k: u32) -> libc::sock_filter {
        libc::sock_filter {
            code: code as u16,
            jt: 0,
            jf: 0,
            k,
        }
    }
    const fn jump(k: u32, jt: u8, jf: u8) -> libc::sock_filter {
        libc::sock_filter {
            code: (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16,
            jt,
            jf,
            k,
        }
    }
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xc000003e;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xc00000b7;
    const LOAD: u32 = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    const RET: u32 = libc::BPF_RET | libc::BPF_K;
    const DENY: u32 = libc::SECCOMP_RET_ERRNO | libc::EPERM as u32;

    let filter = [
        stmt(LOAD, 4), // seccomp_data.arch
        jump(ARCH, 1, 0),
        stmt(RET, libc::SECCOMP_RET_KILL_PROCESS),
        stmt(LOAD, 0), // seccomp_data.nr
        #[cfg(target_arch = "x86_64")]
        libc::sock_filter {
            code: (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16,
            jt: 0,
            jf: 1,
            k: 0x40000000,
        },
        #[cfg(target_arch = "x86_64")]
        stmt(RET, DENY), // Reject the x32 syscall ABI.
        #[cfg(target_arch = "x86_64")]
        jump(libc::SYS_fork as u32, 0, 1),
        #[cfg(target_arch = "x86_64")]
        stmt(RET, DENY),
        #[cfg(target_arch = "x86_64")]
        jump(libc::SYS_vfork as u32, 0, 1),
        #[cfg(target_arch = "x86_64")]
        stmt(RET, DENY),
        jump(libc::SYS_clone3 as u32, 0, 1),
        // libc falls back to clone, whose flags seccomp can inspect.
        stmt(RET, libc::SECCOMP_RET_ERRNO | libc::ENOSYS as u32),
        jump(libc::SYS_clone as u32, 0, 4),
        stmt(LOAD, 16), // seccomp_data.args[0], clone flags
        libc::sock_filter {
            code: (libc::BPF_JMP | libc::BPF_JSET | libc::BPF_K) as u16,
            jt: 1,
            jf: 0,
            k: libc::CLONE_THREAD as u32,
        },
        stmt(RET, DENY),
        stmt(RET, libc::SECCOMP_RET_ALLOW),
        stmt(RET, libc::SECCOMP_RET_ALLOW),
    ];
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_ptr() as *mut _,
    };
    // SAFETY: prctl sets this wrapper process before exec; it retains no userspace pointer.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `program` points to the valid filter array above for the duration of this call.
    if unsafe { libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[path = "exec_tests.rs"]
mod tests;
