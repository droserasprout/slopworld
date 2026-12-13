#[path = "src/version.rs"]
mod version;

#[path = "build/web_bundle.rs"]
mod web_bundle;

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() -> std::io::Result<()> {
    protobuf()?;
    web_bundle::generate()?;
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/version.rs");
    println!("cargo:rerun-if-env-changed=SLOPWORLD_BUILD_VERSION");

    let fallback = env!("CARGO_PKG_VERSION");
    let explicit = env::var("SLOPWORLD_BUILD_VERSION").ok();
    let profile = env::var("PROFILE").unwrap_or_default();
    // Only release builds read Git: a debug stamp that changed per commit would
    // rebuild every slopd target after each commit or branch switch.
    let version = match version::source(explicit.as_deref(), &profile) {
        version::Source::Explicit(version) => version,
        version::Source::Development => version::development(fallback),
        version::Source::Git => {
            watch_git();
            version_from_git(fallback)
        }
    };

    println!("cargo:rustc-env=SLOPWORLD_VERSION={version}");
    Ok(())
}

// rev-parse resolves both ordinary repositories and linked-worktree metadata.
// Version resolution uses commits and tags, not the index. Watching the index
// would rebuild the binaries after staging or a Git status refresh. Every
// watched path must exist: Cargo reruns the script on every build while a
// `rerun-if-changed` path is missing.
fn watch_git() {
    let repo = env!("CARGO_MANIFEST_DIR").to_string() + "/..";
    let git_path = |path: &str| {
        git(
            &repo,
            &["rev-parse", "--path-format=absolute", "--git-path", path],
        )
        .map(PathBuf::from)
    };
    for path in ["HEAD", "packed-refs", "refs/tags"] {
        if let Some(resolved) = git_path(path).filter(|resolved| resolved.exists()) {
            println!("cargo:rerun-if-changed={}", resolved.display());
        }
    }
    let common_dir = git(
        &repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .map(PathBuf::from);
    let active_ref = git(&repo, &["symbolic-ref", "-q", "HEAD"]);
    if let (Some(common_dir), Some(active_ref)) = (common_dir, active_ref)
        && let Some(resolved) = git_path(&active_ref)
        && let Some(watched) = version::ref_watch_path(&common_dir, &resolved)
    {
        println!("cargo:rerun-if-changed={}", watched.display());
    }
}

fn version_from_git(fallback: &str) -> String {
    let repo = env!("CARGO_MANIFEST_DIR").to_string() + "/..";
    let tag = git(
        &repo,
        &[
            "describe",
            "--tags",
            "--exact-match",
            "--match",
            "v[0-9]*.[0-9]*.[0-9]*",
            "HEAD",
        ],
    );
    let hash = git(&repo, &["rev-parse", "--short", "HEAD"]);
    let date = Command::new("date")
        .args(["-u", "+%Y%m%d"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|date| !date.is_empty())
        .unwrap_or_else(|| "00000000".to_string());

    version::resolve(fallback, tag.as_deref(), hash.as_deref(), &date)
}

fn git(repo: &str, args: &[&str]) -> Option<String> {
    Command::new("git")
        .args(["-C", repo])
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn protobuf() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=../shared/slopworld.proto");
    let mut config = prost_build::Config::new();
    config.message_attribute(
        ".",
        "#[derive(serde::Serialize, serde::Deserialize)] #[serde(default, deny_unknown_fields)]",
    );
    config.boxed(".slopworld.PresetRequest.definition.sandbox");
    config.boxed(".slopworld.PresetRequest.definition.command");
    config.enum_attribute(".", "#[derive(serde::Serialize, serde::Deserialize)]");
    let files = config.load_fds(&["../shared/slopworld.proto"], &["../shared"])?;
    for file in &files.file {
        for message in &file.message_type {
            for field in &message.field {
                if field.proto3_optional.unwrap_or(false)
                    || (field.r#type == Some(11) && field.label != Some(3))
                {
                    config.field_attribute(
                        format!(".slopworld.{}.{}", message.name(), field.name()),
                        r#"#[serde(skip_serializing_if="Option::is_none")]"#,
                    );
                }
            }
        }
    }
    for name in [
        ".slopworld.Project.expanded_dir",
        ".slopworld.SandboxPreset.source",
        ".slopworld.CommandPreset.source",
    ] {
        config.field_attribute(name, "#[serde(skip_serializing)]");
    }
    config.compile_fds(files)
}
