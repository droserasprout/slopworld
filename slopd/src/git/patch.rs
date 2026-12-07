//! Bounded, plain unified patches for the browser's diff reader.
use anyhow::{Context, Result, bail, ensure};
use std::{
    path::{Component, Path},
    process::Stdio,
};
use tokio::io::AsyncReadExt;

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
                let empty = super::run(root, &["hash-object", "-t", "tree", "--stdin"]).await?;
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
            ensure!(
                tokio::fs::symlink_metadata(root.join(path))
                    .await
                    .is_ok_and(|meta| meta.is_file() || meta.is_symlink()),
                "Choose one untracked file."
            );
            cmd.args(["--no-index", "--", "/dev/null"]);
        }
        _ => bail!("Unknown diff mode."),
    }
    if mode != "untracked" {
        cmd.arg("--");
    }
    let mut child = cmd
        .args(paths)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut bytes = Vec::new();
    let limit = crate::files::preview::READ_LIMIT;
    child
        .stdout
        .take()
        .context("Missing Git output")?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(
        bytes.len() as u64 <= limit,
        "Patch exceeds the 512 KiB preview limit."
    );
    let status = child.wait().await?;
    ensure!(
        status.success() || (mode == "untracked" && status.code() == Some(1)),
        "Git could not read this patch ({status})."
    );
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
