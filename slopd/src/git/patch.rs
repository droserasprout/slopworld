//! Bounded, plain unified patches for the browser's diff reader.
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Component, Path},
    time::{Duration, Instant},
};

/// A patch larger than the preview limit is refused; Git gets this long to produce it.
const PATCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Enough of Git's complaint to explain a failure in the pane.
const STDERR_LIMIT: usize = 4096;
/// Names of untracked files listed for one patch; more than this is refused, not cut short.
const UNTRACKED_LIST_LIMIT: usize = 1024 * 1024;

pub(crate) async fn read(root: &Path, mode: &str, paths: &[String], base: &str) -> Result<String> {
    ensure!(root.is_absolute(), "Choose a repository.");
    for path in paths {
        ensure!(
            !path.is_empty()
                && Path::new(path)
                    .components()
                    .all(|p| matches!(p, Component::Normal(_))),
            "Invalid repository path."
        );
    }
    let deadline = Instant::now() + PATCH_TIMEOUT;
    // Working-tree patches also show new files, as the change count does. They are added
    // with intent-to-add to a private copy of the index, so one diff covers both and the
    // repository's own index is never written.
    let intent_index = if matches!(mode, "working" | "unstaged") {
        intent_index(root, paths, deadline).await?
    } else {
        None
    };
    let mut cmd = super::inspection_command(root);
    if let Some(index) = &intent_index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    cmd.args([
        "--literal-pathspecs",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
    ]);
    match mode {
        "staged" => {
            cmd.arg("--cached");
        }
        "unstaged" => {}
        "working" => {
            if super::head_exists(root).await? {
                cmd.arg("HEAD");
            } else {
                let empty = super::run(root, &["hash-object", "-t", "tree", "/dev/null"]).await?;
                cmd.arg(empty.trim());
            }
        }
        "committed" => {
            ensure!(
                matches!(base.len(), 40 | 64) && base.bytes().all(|b| b.is_ascii_hexdigit()),
                "Invalid merge base."
            );
            cmd.args([base, "HEAD"]);
        }
        "untracked" => {
            let [path] = paths else {
                bail!("Choose one untracked file.");
            };
            untracked_inside(root, path).await?;
            cmd.args(["--no-index", "--", "/dev/null"]);
        }
        _ => bail!("Unknown diff mode."),
    }
    if mode != "untracked" {
        cmd.arg("--");
    }
    cmd.args(paths);
    let output = crate::process::run_bounded(
        &mut cmd,
        remaining(deadline),
        crate::process::CaptureLimits {
            stdout: crate::files::preview::READ_LIMIT_BYTES,
            stderr: STDERR_LIMIT,
        },
    )
    .await?;
    drop(intent_index);
    // `--no-index` exits 1 when the files differ, which an untracked file always does.
    let status = output.status;
    if !(status.success() || (mode == "untracked" && status.code() == Some(1))) {
        let reason = String::from_utf8_lossy(&output.stderr);
        let reason = reason.trim();
        if reason.is_empty() {
            bail!("Git could not read this patch ({status}).");
        }
        bail!("Git could not read this patch: {reason}");
    }
    ensure!(
        !output.stdout_truncated,
        "Patch exceeds the 8 MiB preview limit."
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn remaining(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

fn git_failure(step: &str, output: &crate::process::BoundedOutput) -> anyhow::Error {
    let reason = String::from_utf8_lossy(&output.stderr);
    anyhow::anyhow!("Git could not {step}: {}", reason.trim())
}

/// A temporary copy of the index in which every untracked file under `paths` is added with
/// intent-to-add, or `None` when there is none. The file is removed when dropped.
async fn intent_index(
    root: &Path,
    paths: &[String],
    deadline: Instant,
) -> Result<Option<tempfile::TempPath>> {
    let limits = || crate::process::CaptureLimits {
        stdout: UNTRACKED_LIST_LIMIT,
        stderr: STDERR_LIMIT,
    };
    let mut list = super::inspection_command(root);
    list.env("GIT_OPTIONAL_LOCKS", "0")
        .args([
            "--literal-pathspecs",
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
        ])
        .args(paths);
    let listed = crate::process::run_bounded(&mut list, remaining(deadline), limits()).await?;
    if !listed.status.success() {
        return Err(git_failure("list new files", &listed));
    }
    ensure!(!listed.stdout_truncated, "Too many new files to show.");
    // A nested repository is listed as `dir/`; adding it would record a gitlink.
    let names: Vec<&[u8]> = listed
        .stdout
        .split(|b| *b == 0)
        .filter(|name| !name.is_empty() && !name.ends_with(b"/"))
        .collect();
    if names.is_empty() {
        return Ok(None);
    }

    let mut locate = super::inspection_command(root);
    locate.args(["rev-parse", "--git-path", "index"]);
    let located = crate::process::run_bounded(&mut locate, remaining(deadline), limits()).await?;
    if !located.status.success() {
        return Err(git_failure("find the index", &located));
    }
    let source = root.join(String::from_utf8_lossy(&located.stdout).trim_end());
    let copy = tempfile::Builder::new()
        .prefix("slopd-index-")
        .tempfile()
        .context("creating a temporary index")?
        .into_temp_path();
    match tokio::fs::copy(&source, &copy).await {
        Ok(_) => {}
        // No index yet: Git starts an empty one, but not from an empty file.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            tokio::fs::remove_file(&copy).await?;
        }
        Err(error) => return Err(error).context("copying the index"),
    }

    let mut add = super::inspection_command(root);
    add.env("GIT_INDEX_FILE", &copy).args([
        "--literal-pathspecs",
        "add",
        "--intent-to-add",
        "--pathspec-from-file=-",
        "--pathspec-file-nul",
    ]);
    let input = names.join(&0u8);
    let added =
        crate::process::run_bounded_with_stdin(&mut add, &input, remaining(deadline), limits())
            .await?;
    if !added.status.success() {
        return Err(git_failure("add new files to the patch", &added));
    }
    Ok(Some(copy))
}

/// `--no-index` reads any path it is given, so an untracked file must resolve inside the
/// repository: its directories may not lead elsewhere through a symlink. The file itself
/// may be a symlink; Git shows its target text, never the file it points to.
async fn untracked_inside(root: &Path, path: &str) -> Result<()> {
    let file = root.join(path);
    let meta = tokio::fs::symlink_metadata(&file).await;
    ensure!(
        meta.is_ok_and(|meta| meta.is_file() || meta.is_symlink()),
        "Choose one untracked file."
    );
    let parent = file.parent().unwrap_or(root);
    let (root, parent) = tokio::try_join!(
        tokio::fs::canonicalize(root),
        tokio::fs::canonicalize(parent)
    )?;
    ensure!(
        parent.starts_with(&root),
        "This untracked file is outside the repository."
    );
    Ok(())
}
