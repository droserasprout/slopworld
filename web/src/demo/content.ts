//! Canned text for the landing-page demo: file contents, patches and terminal colors.

import type { Run } from "./daemon";

export const dim = (text: string): Run => ["2", text];
export const green = (text: string): Run => ["32", text];
export const red = (text: string): Run => ["31", text];
export const orange = (text: string): Run => ["38;5;209", text];
export const bold = (text: string): Run => ["1", text];

const TEXT: Record<string, string[]> = {
  "slopd/src/sandbox/presets.rs": [
    "//! Sandbox preset loading: user files override supplied ones by name.",
    "",
    "use std::path::{Path, PathBuf};",
    "",
    "/// One bind after `~` and variable expansion.",
    "pub enum Bind {",
    "    Mount(PathBuf),",
    "    Skipped(PathBuf),",
    "}",
    "",
    "pub fn resolve_bind(path: &Path) -> Result<Bind> {",
    "    let expanded = expand(path)?;",
    "    match expanded.symlink_metadata() {",
    "        Ok(meta) if meta.is_symlink() && !expanded.exists() => {",
    "            return Ok(Bind::Skipped(expanded));",
    "        }",
    "        Ok(_) => {}",
    "        Err(_) => return Ok(Bind::Skipped(expanded)),",
    "    }",
    "    Ok(Bind::Mount(expanded))",
    "}",
  ],
  "notes/sandbox-isolation.md": [
    "# Sandbox isolation",
    "",
    "Each agent runs in its own Bubblewrap sandbox. The launch plan",
    "combines project mounts, agent settings and sandbox presets.",
    "",
    "## Traps",
    "",
    "- A missing optional bind is skipped, never fatal.",
    "- Protected paths cannot be mounted through preset fields.",
  ],
  "notes/README.md": ["# Notes", "", "Working notes for agents. One topic per file.", "", "- sandbox-isolation.md"],
  "README.md": [
    "# SlopWorld",
    "",
    "A self-hosted workspace for coding agents.",
    "",
    "## Quick start",
    "",
    "- Install the daemon and start it.",
    "- Pair a browser with `slopctl web pair`.",
  ],
  "AGENTS.md": [
    "# Agent guide",
    "",
    "- Use `just` recipes; do not call cargo directly.",
    "- Report progress with `slopctl task progress`.",
    "- Leave the main checkout alone; work in a worktree.",
  ],
  "Cargo.toml": ["[workspace]", 'members = ["slopd"]', 'resolver = "2"'],
  justfile: [
    "# Run `just` to list recipes.",
    "",
    "test *args:",
    "    cargo test -p slopd {{ args }}",
    "",
    "lint:",
    "    cargo clippy --all-targets",
  ],
  "slopd/Cargo.toml": [
    "[package]",
    'name = "slopd"',
    'version = "0.3.0"',
    'edition = "2024"',
    "",
    "[dependencies]",
    'tokio = { version = "1", features = ["full"] }',
  ],
  "slopd/src/main.rs": [
    "mod sandbox;",
    "mod sessions;",
    "",
    "#[tokio::main]",
    "async fn main() -> Result<()> {",
    "    let config = Config::load()?;",
    "    sessions::adopt_running(&config).await?;",
    "    serve(config).await",
    "}",
  ],
  "slopd/src/sandbox/mod.rs": [
    "//! Launch plans for sandboxed agents.",
    "",
    "mod plan;",
    "mod presets;",
    "",
    "pub use plan::Plan;",
  ],
  "slopd/src/sandbox/plan.rs": [
    "//! The mounts of one launch, in the order Bubblewrap applies them.",
    "",
    "fn collect_binds(preset: &SandboxPreset) -> Result<Vec<PathBuf>> {",
    "    let mut binds = Vec::new();",
    "    for path in &preset.ro {",
    "        match resolve_bind(path)? {",
    "            Bind::Mount(path) => binds.push(path),",
    "            // Named in the preview, so a skipped mount is never a surprise.",
    "            Bind::Skipped(path) => skipped.push(path),",
    "        }",
    "    }",
    "    Ok(binds)",
    "}",
  ],
  "slopd/src/sandbox/presets_tests.rs": [
    "#[test]",
    "fn skips_dangling_symlink() {",
    "    let dir = tempdir().unwrap();",
    '    symlink(dir.path().join("gone"), dir.path().join("link")).unwrap();',
    '    let bind = resolve_bind(&dir.path().join("link")).unwrap();',
    "    assert!(matches!(bind, Bind::Skipped(_)));",
    "}",
  ],
  "slopd/src/sessions/mod.rs": [
    "//! Agent and shell sessions, each a tmux session the daemon adopts.",
    "",
    "mod tmux;",
  ],
  "slopd/src/sessions/tmux.rs": [
    "//! The tmux server the sessions live in.",
    "",
    "pub async fn adopt_running(config: &Config) -> Result<Vec<Session>> {",
    '    let listed = tmux(["list-sessions", "-F", "#{session_name}"]).await?;',
    "    Ok(listed.lines().map(Session::adopt).collect())",
    "}",
  ],
  "docs/book.toml": ["[book]", 'title = "SlopWorld"', 'src = "src"'],
  "web/package.json": [
    "{",
    '  "name": "slopworld-web",',
    '  "private": true,',
    '  "scripts": { "dev": "vite", "build": "vite build" }',
    "}",
  ],
  "web/vite.config.ts": [
    'import { defineConfig } from "vite";',
    'import solid from "vite-plugin-solid";',
    "",
    "export default defineConfig({ plugins: [solid()] });",
  ],
};

/** Hunks of the changed files, as `git diff` prints them under its header lines. */
const HUNKS: Record<string, string[]> = {
  "slopd/src/sandbox/presets.rs": [
    "@@ -212,11 +212,16 @@ fn resolve_bind(path: &Path) -> Result<Bind>",
    "     let expanded = expand(path)?;",
    "-    if !expanded.exists() {",
    "-        return Err(PresetError::MissingSource(expanded));",
    "-    }",
    "+    // A dangling symlink has metadata but no target: skip it like any",
    "+    // other missing optional bind instead of failing the launch.",
    "+    match expanded.symlink_metadata() {",
    "+        Ok(meta) if meta.is_symlink() && !expanded.exists() => {",
    "+            return Ok(Bind::Skipped(expanded));",
    "+        }",
    "+        Ok(_) => {}",
    "+        Err(_) => return Ok(Bind::Skipped(expanded)),",
    "+    }",
    "     Ok(Bind::Mount(expanded))",
  ],
  "slopd/src/sandbox/plan.rs": [
    "@@ -88,8 +88,13 @@ fn collect_binds(preset: &SandboxPreset) -> Result<Vec<PathBuf>>",
    "     for path in &preset.ro {",
    "-        binds.push(resolve_bind(path)?);",
    "-    }",
    "+        match resolve_bind(path)? {",
    "+            Bind::Mount(path) => binds.push(path),",
    "+            // Named in the preview, so a skipped mount is never a surprise.",
    "+            Bind::Skipped(path) => skipped.push(path),",
    "+        }",
    "+    }",
    "     Ok(binds)",
  ],
};

/** A file's text; a file the demo has no text for reads as empty. */
export const fileText = (path: string): string[] => TEXT[path] ?? [];

/** Replace a file's text, as a visitor's save does; `undefined` forgets it. Lasts as long as the page. */
export function setFileText(path: string, lines: string[] | undefined): void {
  if (lines) TEXT[path] = lines;
  else delete TEXT[path];
}

/** `git diff` output for a changed file; one without canned hunks shows as newly added. */
export function patchText(path: string): string {
  const hunks = HUNKS[path];
  const lines = fileText(path);
  const head = hunks
    ? ["index 4c1e9aa..b7d02f3 100644", `--- a/${path}`, `+++ b/${path}`, ...hunks]
    : [
        "new file mode 100644",
        "--- /dev/null",
        `+++ b/${path}`,
        `@@ -0,0 +1,${lines.length} @@`,
        ...lines.map((line) => `+${line}`),
      ];
  return [`diff --git a/${path} b/${path}`, ...head, ""].join("\n");
}
