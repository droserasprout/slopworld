//! Bounded, plain unified patches for the browser's diff reader.
use anyhow::{Result, bail, ensure};
use std::{
    path::{Component, Path},
    time::Duration,
};

/// A patch larger than the preview limit is refused; Git gets this long to produce it.
const PATCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Enough of Git's complaint to explain a failure in the pane.
const STDERR_LIMIT: usize = 4096;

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
    let mut cmd = super::inspection_command(root);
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
        PATCH_TIMEOUT,
        crate::process::CaptureLimits {
            stdout: crate::files::preview::READ_LIMIT_BYTES,
            stderr: STDERR_LIMIT,
        },
    )
    .await?;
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
        "Patch exceeds the 512 KiB preview limit."
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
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
