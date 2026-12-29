//! Own isolated test processes, temporary tmux socket lifetimes and host-independent Git.
use std::path::PathBuf;

/// Own the socket directory until every test client and recovery handle is done.
pub(crate) struct TmuxSocket {
    pub(crate) path: String,
    directory: PathBuf,
}

impl TmuxSocket {
    pub(crate) fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("slop-tmux-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).expect("test tmux directory");
        Self {
            path: directory.join("socket").to_str().unwrap().to_owned(),
            directory,
        }
    }
}

impl Drop for TmuxSocket {
    fn drop(&mut self) {
        // Stop the server before removing its socket, including after a panic.
        drop(
            std::process::Command::new("tmux")
                .args(["-S", &self.path, "kill-server"])
                .output(),
        );
        drop(std::fs::remove_dir_all(&self.directory));
    }
}

pub(crate) fn isolated() -> Option<PathBuf> {
    isolated_with_env(|_, _| {})
}

/// An isolated run with its own home directory, which is returned.
pub(crate) fn isolated_home() -> Option<PathBuf> {
    let root = isolated_with_env(|command, root| {
        std::fs::create_dir_all(root.join("home")).unwrap();
        command.env("HOME", root.join("home"));
    })?;
    Some(root.join("home"))
}

/// Configure the child's environment before its test harness or runtime starts threads.
pub(crate) fn isolated_with_env(
    configure: impl FnOnce(&mut std::process::Command, &std::path::Path),
) -> Option<PathBuf> {
    let thread = std::thread::current();
    let name = thread.name()?;
    if std::env::var("SLOPD_ISOLATED_TEST").as_deref() == Ok(name) {
        return Some(PathBuf::from(std::env::var_os("SLOPD_TEST_ROOT")?));
    }
    let root = std::env::temp_dir().join(format!("slopd-isolated-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(root.join("cache")).unwrap();
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", name, "--nocapture"])
        .env("SLOPD_ISOLATED_TEST", name)
        .env("SLOPD_TEST_ROOT", &root)
        .env("SLOPD_CONFIG_ROOT", root.join("config"))
        .env("SLOPD_DATA", root.join("data"))
        .env("SLOPD_CACHE", root.join("cache"))
        // An agent's own endpoint would point the child back at the live daemon's file.
        .env_remove("SLOPD_ENDPOINT")
        .env("NO_PROXY", "*")
        .env("no_proxy", "*");
    configure(&mut command, &root);
    let output = command.output();
    let cleanup = std::fs::remove_dir_all(&root);
    let cleanup_failure = cleanup
        .as_ref()
        .err()
        .map(|error| {
            format!(
                "\nisolated test cleanup failed for {}: {error}",
                root.display()
            )
        })
        .unwrap_or_default();
    let output =
        output.unwrap_or_else(|error| panic!("start isolated test: {error}{cleanup_failure}"));
    assert!(
        output.status.success(),
        "isolated test failed:\n{}\n{}{cleanup_failure}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    cleanup.expect("clean isolated test directory");
    None
}

/// Where a test resolves `paths::{config,data,cache}_root`. A test process never sees the
/// developer's real roots (the live daemon's config, token, credentials and sessions):
/// - an isolated() child resolves its own temporary roots, and must stay under the temp dir;
/// - any other test gets a root that does not exist and cannot be created: procfs refuses
///   new entries even for root. Reads see a fresh install; the first write fails, naming
///   this path, so a test that forgot isolated() fails instead of touching live state.
pub(crate) fn application_root(root: crate::shared::application_paths::Root) -> PathBuf {
    use crate::shared::application_paths::Root;
    if !in_isolated_test() {
        let name = match root {
            Root::Config => "config",
            Root::Data => "data",
            Root::Cache => "cache",
        };
        return PathBuf::from(NOT_ISOLATED_ROOT).join(name);
    }
    inside_temp_dir(root.resolve_with(var_os))
}

/// `endpoint::path()` under the same rule as [`application_root`].
pub(crate) fn endpoint_path() -> PathBuf {
    if !in_isolated_test() {
        return PathBuf::from(NOT_ISOLATED_ROOT).join("config/endpoints/local.toml");
    }
    inside_temp_dir(crate::shared::application_paths::Mode::Native.endpoint_path_with(var_os))
}

fn in_isolated_test() -> bool {
    std::env::var_os("SLOPD_ISOLATED_TEST").is_some()
}

fn inside_temp_dir(path: PathBuf) -> PathBuf {
    assert!(
        path.is_absolute() && path.starts_with(std::env::temp_dir()),
        "isolated test resolved a daemon path outside {}: {}",
        std::env::temp_dir().display(),
        path.display()
    );
    path
}

/// The unusable root a test outside isolated() resolves; its name says what to fix.
pub(crate) const NOT_ISOLATED_ROOT: &str = "/proc/slopd-test-without-isolated";

// Dynamic provider URLs and catalog failure fixtures use an isolated process-local
// overlay. Native environment mutation would race with HTTP or Tokio helper threads.
static ENVIRONMENT: std::sync::Mutex<std::collections::BTreeMap<String, std::ffi::OsString>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(crate) fn set_env(key: &str, value: impl AsRef<std::ffi::OsStr>) {
    assert!(std::env::var_os("SLOPD_ISOLATED_TEST").is_some());
    ENVIRONMENT
        .lock()
        .unwrap()
        .insert(key.into(), value.as_ref().into());
}

pub(crate) fn var_os(key: &str) -> Option<std::ffi::OsString> {
    let value = ENVIRONMENT.lock().unwrap().get(key).cloned();
    value.or_else(|| std::env::var_os(key))
}

pub(crate) fn var(key: &str) -> Result<String, std::env::VarError> {
    var_os(key)
        .ok_or(std::env::VarError::NotPresent)?
        .into_string()
        .map_err(std::env::VarError::NotUnicode)
}

/// A private, uniquely named fixture directory that removes itself after the test.
pub(crate) struct Fixture(PathBuf);

impl std::ops::Deref for Fixture {
    type Target = std::path::Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl AsRef<std::path::Path> for Fixture {
    fn as_ref(&self) -> &std::path::Path {
        &self.0
    }
}

impl AsRef<std::ffi::OsStr> for Fixture {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.0.as_os_str()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        match std::fs::remove_dir_all(&self.0) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) if std::thread::panicking() => {
                eprintln!(
                    "could not remove test fixture {}: {error}",
                    self.0.display()
                );
            }
            Err(error) => panic!(
                "could not remove test fixture {}: {error}",
                self.0.display()
            ),
        }
    }
}

/// Write a fixture script that a test, the daemon or a tool will execute.
///
/// A process forked by another test thread inherits every descriptor open at that
/// moment and keeps it until its own exec, so a script written with `std::fs::write`
/// can still have a writer when it is executed, which fails with ETXTBSY (SW-114,
/// SW-189). A short-lived `sh` writes the file instead: this process never holds a
/// writable descriptor for it, and the shell has exited before the script is used.
pub(crate) fn write_executable(path: &std::path::Path, script: &str, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let status = std::process::Command::new("/bin/sh")
        .args(["-c", "printf '%s' \"$2\" > \"$1\"", "sh"])
        .arg(path)
        .arg(script)
        .status()
        .expect("start sh to write a fixture script");
    assert!(status.success(), "write fixture script {}", path.display());
    // chmod opens no descriptor, so it may run in this process.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A test hook: the first task to reach it signals the first `Notify`, then waits for the second.
pub(crate) type Pause = std::sync::Mutex<
    Option<(
        std::sync::Arc<tokio::sync::Notify>,
        std::sync::Arc<tokio::sync::Notify>,
    )>,
>;

/// Arm `slot` for the next task that reaches it; returns its `reached` and `release`.
pub(crate) fn pause(
    slot: &Pause,
) -> (
    std::sync::Arc<tokio::sync::Notify>,
    std::sync::Arc<tokio::sync::Notify>,
) {
    let reached = std::sync::Arc::new(tokio::sync::Notify::new());
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    *slot.lock().unwrap() = Some((reached.clone(), release.clone()));
    (reached, release)
}

/// Stop here if a test armed `slot`, until it releases the pause.
pub(crate) async fn pause_at(slot: &Pause) {
    let armed = slot.lock().unwrap().take();
    if let Some((reached, release)) = armed {
        reached.notify_one();
        release.notified().await;
    }
}

/// Waits until `text` is on the pane's screen: tmux has parsed everything written before it.
pub(crate) async fn pane_shows(tmux: &crate::tmux::Tmux, name: &str, text: &str) {
    let shown = async {
        while !tmux
            .capture(name, 0)
            .await
            .unwrap()
            .lines
            .iter()
            .any(|line| line.contains(text))
        {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(20), shown)
        .await
        .unwrap_or_else(|_| panic!("{name} never showed {text}"));
}

pub(crate) fn fixture(tag: &str) -> Fixture {
    let dir = std::env::temp_dir().join(format!("slopd-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    Fixture(dir)
}

// Keep real persistence, Git, tmux and reader attachment. Replace only the final
// sandbox executable so these orchestration tests need no agent or nested sandbox.
pub(crate) fn isolated_worker_runtime() -> Option<std::path::PathBuf> {
    crate::test_support::isolated_with_env(|command, root| {
        let bin = root.join("bin");
        std::fs::create_dir(&bin).unwrap();
        write_executable(
            &bin.join("bwrap"),
            "#!/bin/sh\nfor arg do\n  if [ \"$arg\" = /usr/bin/git ]; then exec /usr/bin/bwrap \"$@\"; fi\ndone\nprintf '\\033[?2004hready> '\nexec /bin/sleep 60\n",
            0o755,
        );
        let mut paths = vec![bin];
        paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        command.env("PATH", std::env::join_paths(paths).unwrap());
    })
}

/// Keep the host's Git configuration out of a test's Git process: no global or system
/// config (signing, hooks, excludes, aliases), no inherited repository overrides, and a
/// fixed identity. Daemon Git spawners apply this too in test builds.
pub(crate) fn isolate_git(command: &mut std::process::Command) {
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_COMMON_DIR",
        "GIT_CONFIG",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
    ] {
        command.env_remove(key);
    }
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "SlopWorld Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "SlopWorld Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid");
}

/// A `git` command for test fixtures, isolated from the host's Git configuration.
pub(crate) fn git() -> std::process::Command {
    let mut command = std::process::Command::new("git");
    isolate_git(&mut command);
    command
}

/// Run Git in `dir` for a fixture step that must succeed; returns its standard output.
pub(crate) fn run_git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = git().arg("-C").arg(dir).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The Tokio form of [`git`].
pub(crate) fn async_git() -> tokio::process::Command {
    tokio::process::Command::from(git())
}

/// Resolved preset names without the `hide-*` and `protect-*` lists that off switches and `global` add.
pub(crate) fn without_default_hides(names: Vec<String>) -> Vec<String> {
    names
        .into_iter()
        .filter(|name| !name.starts_with("hide-") && !name.starts_with("protect-"))
        .collect()
}

/// The live catalog plus test presets, replacing any of the same name.
pub(crate) fn table_with(
    presets: impl IntoIterator<Item = crate::presets::SandboxPreset>,
) -> crate::presets::Table {
    let mut table = (*crate::presets::table()).clone();
    for preset in presets {
        table
            .sandbox
            .retain(|existing| existing.name != preset.name);
        table.sandbox.push(preset);
    }
    table
}

/// Create every app's default profile, empty, as the first launch of an isolated test needs.
pub(crate) fn default_profiles(table: &crate::presets::Table) {
    for app in crate::profiles::APPS {
        if crate::profiles::dir(app.name, crate::profiles::DEFAULT).is_ok_and(|dir| !dir.exists()) {
            crate::profiles::create(table, app.name, crate::profiles::DEFAULT, false).unwrap();
        }
    }
}

// Configuration records with only the fields a test is about; the rest keep their defaults.
impl crate::config::SessionCfg {
    pub(crate) fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }

    pub(crate) fn in_project(mut self, project: impl Into<String>) -> Self {
        self.project = project.into();
        self
    }

    pub(crate) fn with_state_id(mut self, state_id: impl Into<String>) -> Self {
        self.state_id = state_id.into();
        self
    }
}

impl crate::credentials::Cap {
    /// A valid credential of the agent `name`.
    pub(crate) fn scoped(name: impl Into<String>) -> Self {
        Self::Scoped(crate::credentials::AgentCredential {
            grantor: name.into(),
            revoked: Default::default(),
        })
    }
}

impl crate::config::ProjectCfg {
    pub(crate) fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }

    pub(crate) fn at(name: impl Into<String>, dir: impl Into<String>) -> Self {
        Self {
            dir: dir.into(),
            ..Self::named(name)
        }
    }

    pub(crate) fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }
}

impl crate::config::LibraryItemCfg {
    pub(crate) fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Default::default()
        }
    }

    pub(crate) fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    pub(crate) fn with_kind(mut self, kind: crate::config::LibraryItemKind) -> Self {
        self.kind = kind;
        self
    }

    pub(crate) fn in_project(mut self, project: impl Into<String>) -> Self {
        self.project = project.into();
        self
    }
}

impl crate::tmux::Tmux {
    /// An 80x24 sandboxed pane in `/tmp` that only sleeps, for tests that need a live pane.
    pub(crate) async fn spawn_sleeping(&self, name: &str, seconds: &str) -> anyhow::Result<String> {
        self.spawn_sleeper(name, seconds, false).await
    }

    /// As [`Self::spawn_sleeping`] for a minute, on the host when `host` is set.
    pub(crate) async fn spawn_idle(&self, name: &str, host: bool) -> anyhow::Result<String> {
        self.spawn_sleeper(name, "60", host).await
    }

    async fn spawn_sleeper(&self, name: &str, seconds: &str, host: bool) -> anyhow::Result<String> {
        let argv = ["sleep".into(), seconds.into()];
        self.spawn(name, "/tmp", 80, 24, &argv, host).await
    }
}

/// JSON text that nests `{"$serde_json::private::RawValue": "..."}` `layers` deep, each layer
/// wrapping the next in 120 brackets (RUSTSEC-2026-0650). serde_json before 1.0.157 restarted
/// its nesting limit inside every layer, so 80 layers (85 KB) overflowed a 2 MiB stack and
/// aborted the process. 120 layers is 176 KB, under the preference document limit.
pub(crate) fn nested_raw_value_json(layers: usize) -> String {
    let mut nested = "1".to_string();
    for _ in 0..layers {
        // \u escapes keep the growth per layer linear rather than doubling backslashes.
        let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }
    nested
}

/// Run `work` on a thread with a tokio worker's 2 MiB stack, so stack depth matches the daemon.
pub(crate) fn on_worker_stack<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn_scoped(scope, work)
            .unwrap()
            .join()
            .unwrap()
    })
}

/// Log lines emitted on this thread while the returned guard lives, without ANSI colour.
/// `#[tokio::test]` runs one thread, so tasks it spawns log here too.
///
/// Tracing keeps its max-level hint and callsite interest in process-wide caches that every
/// new subscriber rebuilds without a lock, so two captures registering at once can leave one
/// filtered out. Captures therefore run one at a time, and rebuild the caches once installed.
pub(crate) fn capture_logs() -> (LogCapture, CapturedLogs) {
    static CAPTURE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let lock = CAPTURE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let logs = CapturedLogs::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(logs.clone())
        .finish();
    let default = tracing::subscriber::set_default(subscriber);
    tracing::callsite::rebuild_interest_cache();
    (
        LogCapture {
            _default: default,
            _lock: lock,
        },
        logs,
    )
}

/// Keeps a [`capture_logs`] subscriber installed and other captures waiting.
pub(crate) struct LogCapture {
    // Dropped first: the subscriber is gone before the next capture may start.
    _default: tracing::subscriber::DefaultGuard,
    _lock: std::sync::MutexGuard<'static, ()>,
}

#[derive(Clone, Default)]
pub(crate) struct CapturedLogs(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl CapturedLogs {
    /// Captured lines that contain `needle`.
    pub(crate) fn lines(&self, needle: &str) -> Vec<String> {
        String::from_utf8_lossy(&self.0.lock().unwrap())
            .lines()
            .filter(|line| line.contains(needle))
            .map(str::to_owned)
            .collect()
    }
}

impl std::io::Write for CapturedLogs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CapturedLogs {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}
