//! Host Git mutations must not follow agent-controlled metadata symlinks outside their grant.
//! Landlock confines filesystem writes. Git children apply it to themselves in the
//! [`crate::git::exec`] wrapper, which also forbids repository helpers.
use std::io;
use std::path::Path;

/// Probe the same policy in a disposable child; never restrict a daemon thread.
/// Cache for this daemon lifetime, including container seccomp/LSM restrictions.
pub(crate) fn available() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        crate::git::exec::command("/bin/true", Some(&[]))
            .status()
            .is_ok_and(|status| status.success())
    })
}

/// Confine this process's writes to `paths` (and `/dev/null`); exec keeps the domain.
/// Only the Git exec wrapper calls this, in its own process, never the daemon.
#[cfg(target_os = "linux")]
pub(crate) fn confine(paths: &[&Path]) -> io::Result<()> {
    use landlock::{
        ABI, Access, AccessFs, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset, RulesetAttr,
        RulesetCreatedAttr,
    };
    use std::os::fd::{AsRawFd, OwnedFd};

    // ABI 3 adds Truncate. Require every handled write right so older kernels cannot
    // silently leave a write operation outside the ruleset.
    let write_access =
        AccessFs::from_all(ABI::V3) & !(AccessFs::Execute | AccessFs::ReadFile | AccessFs::ReadDir);
    let mut ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(write_access)
        .and_then(Ruleset::create)
        .map_err(io::Error::other)?;
    for path in paths {
        ruleset = ruleset
            .add_rule(PathBeneath::new(
                PathFd::new(path).map_err(io::Error::other)?,
                write_access,
            ))
            .map_err(io::Error::other)?;
    }
    ruleset = ruleset
        .add_rule(PathBeneath::new(
            PathFd::new("/dev/null").map_err(io::Error::other)?,
            AccessFs::WriteFile,
        ))
        .map_err(io::Error::other)?;
    let ruleset: OwnedFd = Option::from(ruleset).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::Unsupported,
            "Landlock ruleset was not created",
        )
    })?;
    // Restrict with the fd directly: the crate's restrict_self returns success without a
    // domain for some compatibility states, and this guard must never run unconfined.
    // SAFETY: prctl changes only this wrapper process's state before exec.
    if unsafe { nix::libc::prctl(nix::libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `ruleset` is a live Landlock ruleset fd owned for the duration of this call.
    if unsafe {
        nix::libc::syscall(
            nix::libc::SYS_landlock_restrict_self,
            ruleset.as_raw_fd(),
            0,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn confine(_paths: &[&Path]) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "worktree allocation requires Linux Landlock",
    ))
}
