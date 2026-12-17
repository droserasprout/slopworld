use super::*;
use std::ffi::CString;
use std::path::PathBuf;

/// Rerun the current test in a child started by [`command`] with `writable`.
/// Returns `false` in the parent, after asserting the child passed.
fn in_restricted_child(writable: Option<&[&Path]>, env: &[(&str, &OsStr)]) -> bool {
    const CHILD: &str = "SLOPD_GIT_EXEC_TEST_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let mut command = command(std::env::current_exe().unwrap(), writable);
    command
        .args([
            "--exact",
            std::thread::current().name().unwrap(),
            "--nocapture",
        ])
        .env(CHILD, "1")
        .envs(env.iter().copied());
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
    if !in_restricted_child(None, &[]) {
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

#[test]
fn write_grant_confines_writes_and_keeps_the_process_restriction() {
    const ROOT: &str = "SLOPD_GIT_EXEC_TEST_ROOT";
    if std::env::var_os(ROOT).is_none() {
        let root = tempfile::tempdir().unwrap();
        let granted = root.path().join("granted");
        std::fs::create_dir(&granted).unwrap();
        std::fs::create_dir(root.path().join("denied")).unwrap();
        in_restricted_child(
            Some(&[granted.as_path()]),
            &[(ROOT, root.path().as_os_str())],
        );
        assert!(granted.join("written").exists());
        assert!(!root.path().join("denied/written").exists());
        return;
    }
    let root = PathBuf::from(std::env::var_os(ROOT).unwrap());
    std::fs::write(root.join("granted/written"), "ok").unwrap();
    let error = std::fs::write(root.join("denied/written"), "escape").unwrap_err();
    assert_eq!(error.raw_os_error(), Some(nix::libc::EACCES));
    std::fs::write("/dev/null", "discarded").unwrap();
    let error = Command::new("true").status().unwrap_err();
    assert_eq!(error.raw_os_error(), Some(nix::libc::EPERM));
}

/// std falls back from posix_spawn to a fork of the whole daemon when a command has a
/// `pre_exec` hook. The restrictions live in the spawned image instead.
#[test]
fn children_start_the_running_image_without_daemon_side_hooks() {
    let command = command("git", Some(&[Path::new("/repo"), Path::new("/checkout")]));
    assert_eq!(command.get_program(), "/proc/self/exe");
    let args: Vec<_> = command.get_args().collect();
    assert_eq!(
        args,
        [MODE, CONFINE_WRITES, "/repo", "/checkout", PROGRAM, "git"]
    );
}

fn c_args(args: &[&str]) -> Vec<CString> {
    args.iter().map(|arg| CString::new(*arg).unwrap()).collect()
}

#[test]
fn plan_reads_what_command_builds_and_rejects_anything_else() {
    let owned = c_args(&["--", "git", "status"]);
    let args: Vec<&CStr> = owned.iter().map(CString::as_c_str).collect();
    let read = plan(&args).unwrap();
    assert_eq!(read.writable, None);
    assert_eq!(read.program, &args[1..]);

    let owned = c_args(&[CONFINE_WRITES, "--"]);
    let args: Vec<&CStr> = owned.iter().map(CString::as_c_str).collect();
    assert_eq!(plan(&args), None, "a program is required");

    let owned = c_args(&[CONFINE_WRITES, "--", "/bin/true"]);
    let args: Vec<&CStr> = owned.iter().map(CString::as_c_str).collect();
    assert_eq!(plan(&args).unwrap().writable, Some(Vec::new()));

    for malformed in [&["git", "status"][..], &["--write", "/x", "--", "git"]] {
        let owned = c_args(malformed);
        let args: Vec<&CStr> = owned.iter().map(CString::as_c_str).collect();
        assert_eq!(plan(&args), None, "{malformed:?}");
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

    let output = command("/nonexistent/slopd-git-exec-test", None)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(127));
    assert!(String::from_utf8_lossy(&output.stderr).contains("slopd git exec: No such file"));
}
