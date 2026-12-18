use super::*;
use std::ffi::CString;
use std::path::Path;

/// Rerun the current test in a child started by [`command`].
/// Returns `false` in the parent, after asserting the child passed.
fn in_restricted_child() -> bool {
    const CHILD: &str = "SLOPD_GIT_EXEC_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let mut command = command(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            std::thread::current().name().unwrap(),
            "--nocapture",
        ])
        .env(CHILD, "1");
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    false
}

#[test]
fn restriction_blocks_processes_but_allows_threads() {
    if !in_restricted_child() {
        return;
    }

    use nix::libc;
    // SAFETY: this reads the current child process's no_new_privs flag.
    let no_new_privs = unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) };
    assert_eq!(no_new_privs, 1);
    assert_eq!(std::thread::spawn(|| 42).join().unwrap(), 42);
    let error = Command::new("true").status().unwrap_err();
    assert_eq!(error.raw_os_error(), Some(libc::EPERM));
    // SAFETY: the null clone3 arguments deliberately probe the seccomp fallback path.
    let result = unsafe { libc::syscall(libc::SYS_clone3, std::ptr::null::<u8>(), 0) };
    assert_eq!(result, -1);
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::ENOSYS)
    );
    // Raw clone bypasses libc's choice of fork/vfork/clone3 fallback.
    // SAFETY: this raw clone requests a child process with no user-provided stack.
    let result = unsafe { libc::syscall(libc::SYS_clone, libc::SIGCHLD, 0, 0, 0, 0) };
    if result == 0 {
        // SAFETY: the child exits immediately without touching inherited runtime state.
        unsafe { libc::_exit(0) };
    }
    if result > 0 {
        // SAFETY: `result` is the child PID returned by clone above.
        unsafe { libc::waitpid(i32::try_from(result).unwrap(), std::ptr::null_mut(), 0) };
        panic!("process clone unexpectedly allowed");
    }
    assert_eq!(
        std::io::Error::last_os_error().raw_os_error(),
        Some(libc::EPERM)
    );
}

/// The wrapper's argv: the running image in wrapper mode, then the program.
#[test]
fn command_runs_the_program_through_the_running_image() {
    let command = command("git");
    assert_eq!(command.get_program(), "/proc/self/exe");
    let args: Vec<_> = command.get_args().collect();
    assert_eq!(args, [MODE, PROGRAM, "git"]);
}

std::thread_local! {
    /// `fork()` calls made by this thread, counted by a `pthread_atfork` handler.
    static FORKS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Count this thread's real forks. glibc runs `pthread_atfork` handlers in `fork()`, which
/// std uses when a command has a `pre_exec` hook, but not in `posix_spawn`. The counter
/// is per thread, so other tests spawning meanwhile do not disturb it.
fn forks_by_this_thread() -> u32 {
    extern "C" fn counted() {
        FORKS.with(|forks| forks.set(forks.get() + 1));
    }
    static REGISTER: std::sync::Once = std::sync::Once::new();
    REGISTER.call_once(|| {
        // SAFETY: registers a handler that only touches this thread's counter.
        let result = unsafe { nix::libc::pthread_atfork(Some(counted), None, None) };
        assert_eq!(result, 0);
    });
    FORKS.with(std::cell::Cell::get)
}

/// std falls back from posix_spawn to a fork of the whole daemon when a command has a
/// `pre_exec` hook. The real inspection command must start without one.
#[test]
fn inspection_children_start_without_forking_the_daemon() {
    use std::os::unix::process::CommandExt;

    let before = forks_by_this_thread();
    // The probe sees a hook: a command with one forks.
    let mut hooked = Command::new("true");
    // SAFETY: the hook does nothing.
    unsafe { hooked.pre_exec(|| Ok(())) };
    assert!(hooked.status().unwrap().success());
    assert_eq!(
        forks_by_this_thread(),
        before + 1,
        "the fork probe is blind"
    );

    let output = crate::git::repository_std_command(Path::new("/"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        forks_by_this_thread(),
        before + 1,
        "a Git inspection child forked the daemon"
    );
}

fn c_args(args: &[&str]) -> Vec<CString> {
    args.iter().map(|arg| CString::new(*arg).unwrap()).collect()
}

#[test]
fn program_reads_what_command_builds_and_rejects_anything_else() {
    let owned = c_args(&["--", "git", "status"]);
    let args: Vec<&CStr> = owned.iter().map(CString::as_c_str).collect();
    assert_eq!(program(&args), Some(&args[1..]));

    for malformed in [
        &["--"][..],
        &["git", "status"],
        &["--confine-writes", "/x", "--", "git"],
    ] {
        let owned = c_args(malformed);
        let args: Vec<&CStr> = owned.iter().map(CString::as_c_str).collect();
        assert_eq!(program(&args), None, "{malformed:?}");
    }
}

#[test]
fn wrapper_failures_exit_without_running_the_daemon() {
    let output = Command::new("/proc/self/exe")
        .args([MODE, "git", "status"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&output.stderr).contains("slopd git exec: malformed"));
    assert!(output.stdout.is_empty(), "the test harness must not start");

    let output = command("/nonexistent/slopd-git-exec-test")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&output.stderr).contains("slopd git exec: No such file"));
}
