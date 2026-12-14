//! Exercise the real daemon's publication and signal cleanup with private filesystem and tmux roots.
#![cfg(test)]
use std::fs;
use std::net::{SocketAddr, TcpListener};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

#[path = "support/daemon_recovery.rs"]
mod recovery;

#[expect(
    dead_code,
    reason = "the shared wire schema includes other API operations"
)]
mod wire {
    include!(concat!(env!("OUT_DIR"), "/slopworld.rs"));
}

struct Daemon {
    root: PathBuf,
    address: SocketAddr,
    /// Unique per daemon. The address is released before slopd binds it again, so another
    /// test's daemon may own it by then; with its own token that daemon answers 401, not 200.
    token: String,
    child: Option<Child>,
}

impl Daemon {
    /// Stop the daemon with SIGTERM, as systemd does, and start it again.
    fn restart(&mut self) {
        let pid = self.child.as_ref().unwrap().id().to_string();
        assert!(
            Command::new("kill")
                .args(["-TERM", &pid])
                .status()
                .unwrap()
                .success()
        );
        assert!(self.wait().success());
        self.start();
        self.ready();
    }

    fn new(address: SocketAddr) -> Self {
        let id = uuid::Uuid::new_v4();
        let root = std::env::temp_dir().join(format!("slopd-lifecycle-{id}"));
        let token = format!("lifecycle-{id}");
        fs::create_dir_all(root.join("config")).unwrap();
        fs::write(
            root.join("config/config.toml"),
            format!("[daemon]\nbind = '{address}'\ntoken = '{token}'\n"),
        )
        .unwrap();
        Self {
            root,
            address,
            token,
            child: None,
        }
    }

    fn endpoint(&self) -> PathBuf {
        self.root.join("endpoint.toml")
    }

    fn tmux(&self, args: &[&str]) -> std::process::Output {
        Command::new("tmux")
            .env("TMUX_TMPDIR", &self.root)
            .args(["-L", "lifecycle"])
            .args(args)
            .output()
            .unwrap()
    }

    fn start(&mut self) {
        assert!(self.child.is_none());
        let log = fs::File::create(self.root.join("daemon.log")).unwrap();
        self.child = Some(
            Command::new(env!("CARGO_BIN_EXE_slopd"))
                .env("SLOPD_CONFIG_ROOT", self.root.join("config"))
                .env("SLOPD_DATA", self.root.join("data"))
                .env("SLOPD_CACHE", self.root.join("cache"))
                .env("SLOPD_ENDPOINT", self.endpoint())
                .env("TMUX_TMPDIR", &self.root)
                .env("SLOPD_TMUX_SOCKET", "lifecycle")
                .env_remove("SLOPD_RUNTIME")
                .env("NO_PROXY", "*")
                .env("no_proxy", "*")
                // Symbolizing a debug-binary backtrace makes startup errors slow.
                .env_remove("RUST_BACKTRACE")
                .env_remove("RUST_LIB_BACKTRACE")
                .stdin(Stdio::null())
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap(),
        );
    }

    fn logs(&self) -> String {
        fs::read_to_string(self.root.join("daemon.log")).unwrap_or_default()
    }

    fn health(&self, token: &str) -> Result<ureq::http::StatusCode, ureq::Error> {
        ureq::get(&format!("http://{}/api/health", self.address))
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_millis(250)))
            .build()
            .header("x-slop-token", token)
            .call()
            .map(|response| response.status())
    }

    fn ready(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            assert!(
                self.child.as_mut().unwrap().try_wait().unwrap().is_none(),
                "daemon exited before readiness: {}",
                self.logs()
            );
            if self.endpoint().exists()
                && self.health(&self.token).is_ok_and(|status| status == 200)
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "daemon never became ready: {}",
                self.logs()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = self.child.as_mut().unwrap().try_wait().unwrap() {
                self.child.take();
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "daemon did not exit: {}",
                self.logs()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            drop(child.kill());
            drop(child.wait());
        }
        drop(self.tmux(&["kill-server"]));
        drop(fs::remove_dir_all(&self.root));
    }
}

#[test]
fn lifecycle_signals_remove_discovery_and_preserve_tmux_across_restart() {
    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut daemon = Daemon::new(reservation.local_addr().unwrap());
    let output = daemon.tmux(&[
        "-f",
        "/dev/null",
        "new-session",
        "-d",
        "-s",
        "survivor",
        "sleep 120",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pane = daemon
        .tmux(&["display-message", "-p", "-t", "survivor", "#{pane_pid}"])
        .stdout;
    drop(reservation);
    for signal in ["TERM", "INT"] {
        assert!(!daemon.endpoint().exists());
        daemon.start();
        daemon.ready();
        let endpoint: toml::Value =
            toml::from_str(&fs::read_to_string(daemon.endpoint()).unwrap()).unwrap();
        assert_eq!(
            endpoint["url"].as_str(),
            Some(format!("http://{}", daemon.address).as_str())
        );
        assert_eq!(endpoint["token"].as_str(), Some(daemon.token.as_str()));
        assert_eq!(
            fs::metadata(daemon.endpoint())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(daemon.health("wrong").unwrap(), 401);
        assert!(
            Command::new("kill")
                .args([
                    "-s",
                    signal,
                    &daemon.child.as_ref().unwrap().id().to_string()
                ])
                .status()
                .unwrap()
                .success()
        );
        assert!(daemon.wait().success(), "{}", daemon.logs());
        assert!(
            !daemon.endpoint().exists(),
            "stale endpoint after SIG{signal}"
        );
        assert!(
            daemon
                .tmux(&["has-session", "-t", "survivor"])
                .status
                .success()
        );
        assert_eq!(
            daemon
                .tmux(&["display-message", "-p", "-t", "survivor", "#{pane_pid}"])
                .stdout,
            pane
        );
        assert!(
            TcpListener::bind(daemon.address).is_ok(),
            "listener survived shutdown"
        );
    }
}

#[test]
fn lifecycle_occupied_listener_fails_without_publishing_discovery_or_starting_tmux() {
    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut daemon = Daemon::new(reservation.local_addr().unwrap());
    daemon.start();
    assert!(!daemon.wait().success());
    assert!(
        daemon.logs().contains("reserving daemon endpoint"),
        "{}",
        daemon.logs()
    );
    assert!(!daemon.endpoint().exists());
    assert!(!fs::read_dir(&daemon.root).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("tmux-")
    }));
    assert!(!daemon.root.join("data").exists());
}

#[test]
fn board_cli_edits_are_transactional_and_survive_restart() {
    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut daemon = Daemon::new(reservation.local_addr().unwrap());
    drop(reservation);
    use prost::Message;
    let project = "1111111111111111";
    let configs = daemon.root.join("config/projects");
    fs::create_dir_all(&configs).unwrap();
    fs::write(
        configs.join(format!("{project}.toml")),
        format!("storage_order = 0\nid = '{project}'\nname = 'Repo'\ndir = '/tmp'\n"),
    )
    .unwrap();
    daemon.start();
    daemon.ready();
    let board = |daemon: &Daemon, args: &[&str]| -> serde_json::Value {
        let output = Command::new(env!("CARGO_BIN_EXE_slopctl"))
            .args(["--json", "board"])
            .args(args)
            .env("SLOPD_URL", format!("http://{}", daemon.address))
            .env("SLOPD_TOKEN", &daemon.token)
            .env("SLOPWORLD_SESSION", "host")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    assert!(board(&daemon, &["list"]).as_array().unwrap().is_empty());
    ureq::post(&format!("http://{}/api/boards", daemon.address))
        .header("x-slop-token", &daemon.token)
        .header("content-type", "application/x-protobuf")
        .send(
            wire::BoardEdit {
                board: project.into(),
                action: "enable-board".into(),
                text: "Repo".into(),
                ..Default::default()
            }
            .encode_to_vec()
            .as_slice(),
        )
        .unwrap();
    // Columns go by name and cards by key; edits answer with what they changed.
    let added = board(&daemon, &["add-column", "Review"]);
    let columns = added["columns"].as_array().unwrap();
    let backlog = columns[0]["id"].as_str().unwrap();
    let review = columns[4]["id"].as_str().unwrap();
    let add = format!(
        "add-card --board Repo {backlog} Check protocol --description Steps --label wire --priority high"
    );
    let added = board(&daemon, &add.split(' ').collect::<Vec<_>>());
    assert_eq!(added["title"], "Check protocol");
    // The details land with the card in the same edit.
    assert_eq!(
        (&added["description"], &added["labels"], &added["priority"]),
        (
            &serde_json::json!("Steps"),
            &serde_json::json!(["wire"]),
            &serde_json::json!("high")
        )
    );
    let card = added["id"].as_str().unwrap();
    let key = added["key"].as_str().unwrap();
    board(&daemon, &["assign", key, "reviewer"]);
    // Links name known targets; a card link is stored by the target card's ID.
    let other = board(
        &daemon,
        &["add-card", "--board", "Repo", backlog, "Follow-up"],
    );
    board(
        &daemon,
        &["link", key, "card", other["key"].as_str().unwrap()],
    );
    board(&daemon, &["comment", key, "Ready"]);
    let moved = board(&daemon, &["move-card", key, "review"]);
    assert_eq!(moved["column"], "Review");
    board(&daemon, &["move-column", "Review", "--before", backlog]);
    // Inspect through an independent connection while the daemon is live.
    {
        let db = rusqlite::Connection::open(daemon.root.join("data/boards.sqlite3")).unwrap();
        let location: String = db
            .query_row("SELECT col FROM cards WHERE id=?", [card], |r| r.get(0))
            .unwrap();
        assert_eq!(location, review);
    }
    daemon.restart();
    let shown = board(&daemon, &["show"]);
    let reviewed = &shown["columns"][0]["cards"][0];
    assert_eq!(reviewed["id"], card);
    assert_eq!(reviewed["assignee"], "reviewer");
    assert_eq!(reviewed["comment_count"], 1); // `show` lists summaries; `card` reads comments.
    assert_eq!(reviewed["links"][0]["target"], other["id"]);
    assert_eq!(
        board(&daemon, &["card", key])["comments"][0]["text"],
        "Ready"
    );
}
