//! Git children may inspect repositories but may not fork repository-selected helpers;
//! mutations may also write only beneath their grant ([`crate::worktrees::write_guard`]).
//!
//! The daemon never installs these restrictions in a `pre_exec` hook: std forks instead of
//! using `posix_spawn` when a command has one, copying the page tables of the whole daemon
//! for every Git child. Each child is instead the daemon's own binary, spawned through
//! `/proc/self/exe` in a wrapper mode. A pre-main hook recognises that mode, applies the
//! restrictions to its own small process and execs the program, which inherits them.

use std::ffi::{CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

/// First argument of the wrapper mode. No daemon or test-harness flag matches it.
const MODE: &str = "--slopd-git-exec";
/// Starts the list of write grants; its absence leaves writes unconfined.
const CONFINE_WRITES: &str = "--confine-writes";
/// Ends the wrapper's own arguments; the program and its arguments follow.
const PROGRAM: &str = "--";

/// What the wrapper applies before exec.
#[derive(Debug, PartialEq, Eq)]
struct Plan<'a> {
    /// `Some` confines writes to these paths with Landlock; `None` leaves writes alone.
    writable: Option<Vec<&'a Path>>,
    /// The program and its arguments, `argv[0]` first, looked up on `PATH`.
    program: &'a [&'a CStr],
}

/// A restricted `program` that std can start with `posix_spawn`. Callers append its
/// arguments. `writable` additionally confines its writes to those absolute paths.
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
pub(crate) fn command(program: impl AsRef<OsStr>, writable: Option<&[&Path]>) -> Command {
    // The magic link names the running image, even after an upgrade replaced the file.
    let mut command = Command::new("/proc/self/exe");
    command.arg(MODE);
    if let Some(paths) = writable {
        // Absolute paths can never be mistaken for the `--` that ends the grants.
        debug_assert!(paths.iter().all(|path| path.is_absolute()));
        command.arg(CONFINE_WRITES).args(paths);
    }
    command.arg(PROGRAM).arg(program);
    command
}

#[cfg(not(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
pub(crate) fn command(program: impl AsRef<OsStr>, _writable: Option<&[&Path]>) -> Command {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(program);
    // SAFETY: the callback only returns an error; the child never execs.
    unsafe {
        command.pre_exec(|| Err(std::io::Error::from_raw_os_error(nix::libc::ENOTSUP)));
    }
    command
}

/// Read the wrapper's arguments after [`MODE`]; `None` for anything [`command`] never builds.
fn plan<'a>(args: &'a [&'a CStr]) -> Option<Plan<'a>> {
    let path = |arg: &&'a CStr| Path::new(OsStr::from_bytes(arg.to_bytes()));
    let end = args
        .iter()
        .position(|arg| arg.to_bytes() == PROGRAM.as_bytes())?;
    let (options, rest) = args.split_at(end);
    let program = rest.get(1..)?;
    let writable = match options.split_first() {
        None => None,
        Some((first, paths)) if first.to_bytes() == CONFINE_WRITES.as_bytes() => {
            Some(paths.iter().map(path).collect())
        }
        Some(_) => return None,
    };
    if program.is_empty() {
        return None;
    }
    Some(Plan { writable, program })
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
    let error = match plan(rest) {
        Some(plan) => exec(&plan),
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
fn exec(plan: &Plan<'_>) -> std::io::Error {
    // Landlock opens the granted paths, so confine writes before seccomp is installed.
    if let Some(paths) = &plan.writable
        && let Err(error) = crate::worktrees::write_guard::confine(paths)
    {
        return error;
    }
    if let Err(error) = install() {
        return error;
    }
    let mut argv: Vec<*const nix::libc::c_char> =
        plan.program.iter().map(|arg| arg.as_ptr()).collect();
    let file = argv.first().copied().unwrap_or(std::ptr::null());
    argv.push(std::ptr::null());
    // SAFETY: `file` and `argv` point to NUL-terminated strings (and a NULL-terminated
    // array) that outlive the call; `plan` guarantees a program name.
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
