//! Git status probes for the sidebar's polling path ([`crate::git::status_with_counts`]).
//! Each case runs the same child processes as `GET /api/git`. Fixture repositories live in a
//! disposable directory with Git's user and system configuration disabled, on a warm cache.
//! Timings include process startup, so they depend on the host's load and Git version.
#![expect(
    clippy::expect_used,
    reason = "benchmark fixtures must be valid; failed setup must abort the measurement"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Result, ensure};
use futures::future::join_all;

use super::{Scratch, measure};

const TRACKED: usize = 2_000;
const CHANGED: usize = 200;
const CONCURRENT: usize = 8;

pub(super) fn run() -> Result<()> {
    let scratch = Scratch::new("git")?;
    println!(
        "git fixtures: {TRACKED} tracked files, {CHANGED} changes, {CONCURRENT} concurrent checkouts"
    );
    let clean = repository(&scratch.0.join("clean"))?;
    let modified = repository(&scratch.0.join("modified"))?;
    for index in 0..CHANGED {
        std::fs::write(file(&modified, index), format!("changed {index}\n"))?;
    }
    let untracked = repository(&scratch.0.join("untracked"))?;
    for index in 0..CHANGED {
        let directory = untracked.join(format!("new-{}", index % 20));
        std::fs::create_dir_all(&directory)?;
        std::fs::write(directory.join(format!("{index}.txt")), "new\n")?;
    }
    let linked = linked_worktree(&clean, &scratch.0.join("linked"))?;
    let checkouts = (0..CONCURRENT)
        .map(|index| {
            let path = scratch.0.join(format!("sidebar-{index}"));
            let root = repository(&path)?;
            for change in 0..20 {
                std::fs::write(file(&root, change), format!("edit {change}\n"))?;
            }
            Ok(root)
        })
        .collect::<Result<Vec<_>>>()?;

    // The benchmark binary runs inside the daemon's multi-threaded runtime.
    tokio::task::block_in_place(|| {
        let runtime = tokio::runtime::Handle::current();
        for (label, root) in [
            ("clean", &clean),
            ("modified", &modified),
            ("untracked", &untracked),
            ("linked", &linked),
        ] {
            for counts in [false, true] {
                let name = format!(
                    "git status {label} {}",
                    if counts { "counts" } else { "paths" }
                );
                measure(&name, |_| {
                    runtime
                        .block_on(crate::git::status_with_counts(root, counts))
                        .expect("benchmark git status")
                        .expect("benchmark repository")
                        .changed
                });
            }
        }
        // The sidebar asks for every selected checkout at once; counts share two slots.
        measure(
            &format!("git status {CONCURRENT} checkouts concurrent counts"),
            |_| {
                runtime
                    .block_on(join_all(
                        checkouts
                            .iter()
                            .map(|root| crate::git::status_with_counts(root, true)),
                    ))
                    .into_iter()
                    .map(|status| {
                        status
                            .expect("benchmark git status")
                            .expect("benchmark repository")
                            .changed
                    })
                    .sum()
            },
        );
    });
    Ok(())
}

fn file(root: &Path, index: usize) -> PathBuf {
    root.join(format!("src/{}/file-{index}.txt", index % 40))
}

fn repository(root: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    git(root, &["init", "--quiet", "--initial-branch=main"])?;
    for index in 0..TRACKED {
        let path = file(root, index);
        std::fs::create_dir_all(path.parent().expect("fixture file has a directory"))?;
        std::fs::write(path, format!("line {index}\nsecond line\n"))?;
    }
    git(root, &["add", "--all"])?;
    git(root, &["commit", "--quiet", "--message", "fixture"])?;
    Ok(root.to_path_buf())
}

/// A linked worktree 20 commits ahead of `main`, as the Committed section shows it.
fn linked_worktree(main: &Path, path: &Path) -> Result<PathBuf> {
    let target = path.to_str().expect("scratch paths are UTF-8");
    git(
        main,
        &[
            "worktree", "add", "--quiet", "-b", "feature", target, "main",
        ],
    )?;
    for index in 0..20 {
        std::fs::write(file(path, index), format!("feature {index}\n"))?;
        git(
            path,
            &["commit", "--quiet", "--all", "--message", "feature"],
        )?;
    }
    Ok(path.to_path_buf())
}

fn git(root: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Bench")
        .env("GIT_AUTHOR_EMAIL", "bench@example.invalid")
        .env("GIT_COMMITTER_NAME", "Bench")
        .env("GIT_COMMITTER_EMAIL", "bench@example.invalid")
        .status()?;
    ensure!(
        status.success(),
        "git {args:?} failed in {}",
        root.display()
    );
    Ok(())
}
