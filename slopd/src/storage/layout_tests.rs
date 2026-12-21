//! Startup store validation and recovery authority preserve rejected input bytes.
use super::*;

struct Fixture {
    root: std::path::PathBuf,
    binding: StorageBinding,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("slopd-layout-{}", uuid::Uuid::new_v4()));
        let binding = StorageBinding::new(
            &root.join("config"),
            &root.join("data"),
            &root.join("custom/settings.toml"),
        )
        .unwrap();
        Self { root, binding }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.root));
    }
}

#[tokio::test]
async fn first_startup_persists_a_private_root_credential_and_reuses_it() {
    let f = Fixture::new();
    let first = load(&f.binding).await.unwrap();
    let token = &first.config.daemon.token;
    assert_eq!(token.len(), 32);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    let second = load(&f.binding).await.unwrap();
    assert_eq!(second.config.daemon.token, *token);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&f.binding.settings)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[tokio::test]
async fn existing_settings_without_a_credential_are_rejected_without_rewriting() {
    let f = Fixture::new();
    for text in [
        "",
        "[daemon]\nbind = '127.0.0.1:7717'\n",
        "[daemon]\nbind = '127.0.0.1:7717'\ntoken = ''\n",
        "[daemon]\nbind = '127.0.0.1:7717'\ntoken = '  '\n",
    ] {
        crate::paths::write_private_toml(&f.binding.settings, text).unwrap();
        let error = load(&f.binding).await.unwrap_err();
        assert!(format!("{error:#}").contains("non-empty [daemon] token"));
        assert_eq!(std::fs::read_to_string(&f.binding.settings).unwrap(), text);
    }
}

#[tokio::test]
async fn inline_workspace_is_rejected_and_settings_bytes_are_retained() {
    let f = Fixture::new();
    for section in ["project", "session", "host_terminal", "library"] {
        let text = format!("# retain\n[[{section}]]\nname='inline-record'\n");
        crate::paths::write_private_toml(&f.binding.settings, &text).unwrap();
        let error = load(&f.binding).await.unwrap_err();
        assert!(format!("{error:#}").contains("inline"));
        assert_eq!(std::fs::read_to_string(&f.binding.settings).unwrap(), text);
    }
}

#[tokio::test]
async fn colocated_config_and_data_roots_accept_credentials() {
    let f = Fixture::new();
    let binding = StorageBinding::new(&f.root, &f.root, &f.root.join("settings.toml")).unwrap();
    crate::paths::write_private_toml(&binding.data.join("credentials.toml"), "").unwrap();
    load(&binding).await.unwrap();
}

#[tokio::test]
async fn unknown_recovery_roots_are_rejected_without_mutation() {
    let f = Fixture::new();
    let journal = serde_json::json!({"version":1,"binding": f.binding,
        "files":[{"target":{"root":"unknown","path":"tasks.toml"},"text":"unchanged"}]});
    let path = f.binding.journal().unwrap();
    crate::paths::write_private_toml(&path, &journal.to_string()).unwrap();
    let gate = std::sync::Arc::new(tokio::sync::Mutex::new(()))
        .lock_owned()
        .await;
    let error = crate::storage::transaction::recover(&f.binding, &gate)
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("unknown variant"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), journal.to_string());
    assert!(!f.binding.settings.exists());
}

#[tokio::test]
async fn oversized_usage_intervals_are_clamped_at_startup() {
    let f = Fixture::new();
    let text =
        "[daemon]\nbind = '127.0.0.1:7717'\ntoken = 'secret'\nusage_poll_secs = 9999999999\n";
    crate::paths::write_private_toml(&f.binding.settings, text).unwrap();
    let loaded = load(&f.binding).await.unwrap();
    assert_eq!(
        loaded.config.daemon.usage_poll_secs,
        crate::config::MAX_USAGE_POLL_SECS
    );
    assert_eq!(std::fs::read_to_string(&f.binding.settings).unwrap(), text);
}

#[tokio::test]
async fn retired_timer_items_are_dropped_with_one_warning_each() {
    let f = Fixture::new();
    let timers = f.binding.config.join("timers");
    std::fs::create_dir_all(&timers).unwrap();
    let timer = "name = '{name}'\nkind = 'timer'\nlink = 'project'\n\
        [timer]\nenabled = true\nschedule = '1h'\ntrigger = 'interval'\naction = 'prompt'\n";
    for name in ["Nightly", "Standup"] {
        std::fs::write(
            timers.join(format!("{name}.toml")),
            timer.replace("{name}", name),
        )
        .unwrap();
    }
    std::fs::write(timers.join("broken.toml"), "not = [toml").unwrap();
    std::fs::write(timers.join("notes.txt"), "ignored").unwrap();
    let prompts = f.binding.config.join("prompts");
    std::fs::create_dir_all(&prompts).unwrap();
    std::fs::write(
        prompts.join("Review.toml"),
        "name = 'Review'\nlink = 'project'\ntext = 'Review it'\n",
    )
    .unwrap();

    let (_guard, logs) = crate::test_support::capture_logs();
    let loaded = load(&f.binding).await.unwrap();
    let names: Vec<_> = loaded
        .config
        .library
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert_eq!(names, ["Review"]);
    let warnings = logs.lines("Timers are no longer supported");
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    for name in ["Nightly", "Standup", "broken"] {
        assert_eq!(
            warnings
                .iter()
                .filter(|line| line.contains(&format!("timer={name} ")))
                .count(),
            1,
            "{warnings:?}"
        );
    }
    assert!(
        timers.join("Nightly.toml").exists(),
        "the files stay for the user"
    );
}

/// A daemon from before Timers were retired crashed mid-rename (`Nightly` to `Evening`): its
/// undo journal names `timers/*.toml`. Startup restores the original, drops the half-written
/// rename, retires the journal and then warns about the restored Timer as usual.
#[tokio::test]
async fn an_interrupted_timer_rename_from_before_the_upgrade_recovers_at_startup() {
    let f = Fixture::new();
    let timers = f.binding.config.join("timers");
    std::fs::create_dir_all(&timers).unwrap();
    let nightly = "name = 'Nightly'\nkind = 'timer'\n[timer]\nschedule = '1h'\n";
    std::fs::write(
        timers.join("Evening.toml"),
        nightly.replace("Nightly", "Evening"),
    )
    .unwrap();
    let journal = serde_json::json!({
        "version": 1,
        "binding": f.binding,
        "files": [
            {"target": {"root": "config", "path": "timers/Nightly.toml"}, "text": nightly},
            {"target": {"root": "config", "path": "timers/Evening.toml"}, "text": null},
        ],
    });
    std::fs::create_dir_all(&f.binding.data).unwrap();
    std::fs::write(f.binding.journal().unwrap(), journal.to_string()).unwrap();

    let (_guard, logs) = crate::test_support::capture_logs();
    let loaded = load(&f.binding).await.unwrap();
    assert!(loaded.config.library.is_empty());
    assert_eq!(
        std::fs::read_to_string(timers.join("Nightly.toml")).unwrap(),
        nightly
    );
    assert!(!timers.join("Evening.toml").exists());
    assert!(!f.binding.journal().unwrap().exists());
    let warnings = logs.lines("Timers are no longer supported");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("timer=Nightly "), "{warnings:?}");
}
