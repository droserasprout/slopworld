//! Exercise local log streaming without a daemon or a journal.
#![cfg(unix)]
#![cfg(test)]

use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::Mutex;

// A concurrent fork can inherit a writable fixture script descriptor until exec,
// making another fixture's launch fail with ETXTBSY. Serialize writes and runs.
static FIXTURE_IO: Mutex<()> = Mutex::new(());

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("slopctl-logs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).expect("create log fixture directory");
        Self(path)
    }

    fn source(&self, name: &str, script: &str) {
        let _guard = FIXTURE_IO.lock().unwrap();
        let path = self.0.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).expect("write log fixture command");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .expect("make log fixture command executable");
    }

    fn run(&self, args: &[&str]) -> Output {
        let _guard = FIXTURE_IO.lock().unwrap();
        Command::new(env!("CARGO_BIN_EXE_slopctl"))
            .arg("logs")
            .args(args)
            .env("PATH", &self.0)
            .env("SLOPWORLD_DAEMON_UNIT", "fixture.service")
            .env("SLOPD_ENDPOINT", self.0.join("missing-endpoint.toml"))
            .env_remove("SLOPD_URL")
            .env_remove("SLOPD_TOKEN")
            .output()
            .expect("run slopctl logs")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[test]
fn journal_lines_stream_normalized_without_loading_endpoint() {
    let fixture = Fixture::new();
    fixture.source("journalctl", "printf 'first\\r\\nsecond\\nlast'");
    let output = fixture.run(&[]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"first\nsecond\nlast\n");
    assert!(output.stderr.is_empty());

    let output = fixture.run(&["--json"]);
    assert!(output.status.success());
    let rows: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        rows,
        vec![
            json!({"source":"daemon", "line":"first"}),
            json!({"source":"daemon", "line":"second"}),
            json!({"source":"daemon", "line":"last"}),
        ]
    );
}

#[test]
fn a_failed_journal_keeps_its_output_and_reports_nonzero_exit() {
    let fixture = Fixture::new();
    fixture.source("journalctl", "printf 'partial\\n'; exit 7");
    let output = fixture.run(&[]);
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("daemon log command exited with exit status: 7"),
        "{error}"
    );
    assert_eq!(output.stdout, b"partial\n");
}

#[test]
fn a_missing_journal_reports_start_failure() {
    let fixture = Fixture::new();
    let output = fixture.run(&[]);
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("starting daemon logs"), "{error}");
}

#[test]
fn invalid_utf8_reports_a_reader_failure() {
    let fixture = Fixture::new();
    fixture.source("journalctl", "printf '\\377\\n'");
    let output = fixture.run(&[]);
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("reading daemon logs"), "{error}");
}
