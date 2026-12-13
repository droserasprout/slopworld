use super::*;

#[test]
fn candidate_preparation_restores_a_redacted_root_token() {
    let mut old = Config::default();
    old.daemon.token = "real-root-token".into();
    let mut candidate = old.clone();
    candidate.daemon.token = crate::config::TOKEN_REDACTED.into();

    let change = prepare_candidate(&old, candidate).expect("valid candidate");

    assert_eq!(change.new.daemon.token, old.daemon.token);
}

use crate::config::SessionCfg;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::RwLock;

struct TestRuntime {
    accepted: RwLock<Config>,
    reject: AtomicBool,
    publications: AtomicUsize,
    endpoint_pause: Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>,
    endpoint: Mutex<String>,
    publish_pause: Mutex<Option<(Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>)>>,
}

impl Runtime for TestRuntime {
    async fn snapshot(&self) -> std::sync::Arc<Config> {
        Arc::new(self.accepted.read().await.clone())
    }
    async fn validate(&self, _old: &Config, _new: &Config) -> Result<()> {
        anyhow::ensure!(
            !self.reject.load(Ordering::Acquire),
            "runtime rejected candidate"
        );
        Ok(())
    }
    fn worktrees(&self) -> crate::worktrees::Store {
        crate::worktrees::Store::default()
    }
    async fn publish(&self, change: ConfigChange) -> String {
        let token = change.new.daemon.token.clone();
        let pause = self.publish_pause.lock().unwrap().take();
        if let Some((started, release)) = pause {
            started.notify_one();
            release.notified().await;
        }
        *self.accepted.write().await = change.new;
        self.publications.fetch_add(1, Ordering::AcqRel);
        token
    }
    async fn update_endpoint(&self, token: &str) {
        let pause = self.endpoint_pause.lock().unwrap().take();
        if let Some((started, release)) = pause {
            started.notify_one();
            release.notified().await;
        }
        *self.endpoint.lock().unwrap() = token.to_owned();
    }
}

/// Uses production stores without constructing live sessions or tmux.
pub(super) struct Fixture {
    pub(super) cfg_path: PathBuf,
    owner: Transactions,
    runtime: TestRuntime,
}
impl Fixture {
    pub(super) fn new(mut cfg: Config) -> Self {
        if cfg.daemon.token.trim().is_empty() {
            cfg.daemon.token = "test-root".into();
        }
        let root =
            std::env::temp_dir().join(format!("slopd-config-owner-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let cfg_path = root.join("config.toml");
        let records = records::Records::fixture(&mut cfg, &cfg_path).unwrap();
        let owner = Transactions::new(records, crate::config::catalog::revision(&cfg_path).ok());
        Self {
            cfg_path,
            owner,
            runtime: TestRuntime {
                accepted: RwLock::new(cfg),
                reject: AtomicBool::new(false),
                publications: AtomicUsize::new(0),
                endpoint_pause: Mutex::new(None),
                endpoint: Mutex::new(String::new()),
                publish_pause: Mutex::new(None),
            },
        }
    }
    pub(super) async fn config(&self) -> Config {
        Config::clone(&*self.runtime.snapshot().await)
    }
    pub(super) async fn update_cfg(
        &self,
        mutation: ConfigMutation,
        update: impl FnOnce(&mut Config) -> Result<()>,
    ) -> Result<()> {
        let ((), prepared) = self
            .owner
            .prepare(&self.runtime, mutation, |cfg| {
                update(cfg).map(|()| ((), true))
            })
            .await?;
        self.owner.commit(&self.runtime, prepared.unwrap()).await
    }
    /// Commit an identical project record as the user's explicit save of `project_id`.
    pub(super) async fn save_project_unchanged(&self, project_id: &str) -> Result<()> {
        let ((), prepared) = self
            .owner
            .prepare(&self.runtime, ConfigMutation::ProjectReferences, |_| {
                Ok(((), true))
            })
            .await?;
        let prepared = prepared.unwrap().relink(project_id);
        self.owner.commit(&self.runtime, prepared).await
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(self.cfg_path.parent().unwrap()));
    }
}

fn agent_config() -> Config {
    Config {
        sessions: vec![SessionCfg::named("agent")],
        ..Default::default()
    }
}

#[tokio::test]
async fn dropping_preparation_releases_gate_without_disk_or_runtime_effects() {
    let f = Fixture::new(agent_config());
    let before = f.config().await;
    let path = f
        .owner
        .records
        .binding
        .data
        .join("agents")
        .join(format!("{}.toml", before.sessions[0].state_id));
    let bytes = std::fs::read(&path).unwrap();
    let ((), prepared) = f
        .owner
        .prepare(&f.runtime, ConfigMutation::Agents, |cfg| {
            cfg.sessions[0].label = Some("discarded".into());
            Ok(((), true))
        })
        .await
        .unwrap();
    f.owner.persist.try_lock().unwrap_err();
    drop(prepared);
    drop(f.owner.persist.try_lock().unwrap());
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert_eq!(f.config().await.sessions[0].label, None);
    assert_eq!(f.runtime.publications.load(Ordering::Acquire), 0);
    f.update_cfg(ConfigMutation::Agents, |cfg| {
        cfg.sessions[0].label = Some("retry".into());
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(f.config().await.sessions[0].label.as_deref(), Some("retry"));
}

#[tokio::test]
async fn runtime_rejection_and_unchanged_edits_release_gate_without_publication() {
    let f = Fixture::new(agent_config());
    f.runtime.reject.store(true, Ordering::Release);
    let result = f
        .update_cfg(ConfigMutation::Agents, |cfg| {
            cfg.sessions[0].label = Some("rejected".into());
            Ok(())
        })
        .await;
    assert!(result.unwrap_err().to_string().contains("runtime rejected"));
    drop(f.owner.persist.try_lock().unwrap());
    let (value, prepared) = f
        .owner
        .prepare(&f.runtime, ConfigMutation::Agents, |cfg| {
            cfg.sessions.clear();
            Ok((42, false))
        })
        .await
        .unwrap();
    assert_eq!(value, 42);
    assert!(prepared.is_none());
    drop(f.owner.persist.try_lock().unwrap());
    assert_eq!(f.config().await.sessions.len(), 1);
    assert_eq!(f.runtime.publications.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn persistence_gate_remains_held_until_runtime_publication_finishes() {
    let f = Arc::new(Fixture::new(agent_config()));
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *f.runtime.publish_pause.lock().unwrap() = Some((started.clone(), release.clone()));
    let worker = f.clone();
    let task = tokio::spawn(async move {
        worker
            .update_cfg(ConfigMutation::Agents, |cfg| {
                cfg.sessions[0].label = Some("committed".into());
                Ok(())
            })
            .await
    });
    started.notified().await;
    f.owner.persist.try_lock().unwrap_err();
    assert_eq!(f.config().await.sessions[0].label, None);
    let disk = crate::storage::workspace::Store::<SessionCfg>::load(&f.owner.records.binding)
        .await
        .unwrap();
    assert_eq!(disk.ordered()[0].label.as_deref(), Some("committed"));
    release.notify_one();
    task.await.unwrap().unwrap();
    drop(f.owner.persist.try_lock().unwrap());
    assert_eq!(
        f.config().await.sessions[0].label.as_deref(),
        Some("committed")
    );
}

#[tokio::test]
async fn prepared_change_cannot_commit_through_another_owner() {
    let f = Fixture::new(agent_config());
    let other = Fixture::new(agent_config());
    let ((), prepared) = f
        .owner
        .prepare(&f.runtime, ConfigMutation::Agents, |cfg| {
            cfg.sessions[0].label = Some("wrong owner".into());
            Ok(((), true))
        })
        .await
        .unwrap();
    let error = other
        .owner
        .commit(&other.runtime, prepared.unwrap())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("another transaction owner"));
    drop(f.owner.persist.try_lock().unwrap());
    assert_eq!(f.config().await.sessions[0].label, None);
    assert_eq!(other.config().await.sessions[0].label, None);
    assert_eq!(f.runtime.publications.load(Ordering::Acquire), 0);
    assert_eq!(other.runtime.publications.load(Ordering::Acquire), 0);
}

#[tokio::test]
async fn failed_recovery_prevents_candidate_edit_and_can_be_retried() {
    let f = Fixture::new(agent_config());
    let journal = f.owner.records.binding.journal().unwrap();
    std::fs::write(&journal, "invalid journal").unwrap();
    let result = f
        .owner
        .prepare(
            &f.runtime,
            ConfigMutation::Agents,
            |_| -> Result<((), bool)> {
                panic!("an edit must not observe unrecovered files");
            },
        )
        .await;
    assert!(result.is_err());
    drop(f.owner.persist.try_lock().unwrap());
    assert_eq!(f.runtime.publications.load(Ordering::Acquire), 0);
    std::fs::remove_file(journal).unwrap();
    f.update_cfg(ConfigMutation::Agents, |cfg| {
        cfg.sessions[0].label = Some("recovered".into());
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        f.config().await.sessions[0].label.as_deref(),
        Some("recovered")
    );
}

#[tokio::test]
async fn settings_keep_gate_through_endpoint_update_and_preserve_workspace() {
    let f = Arc::new(Fixture::new(agent_config()));
    let accepted = f.config().await;
    let stamp = f.owner.library_revision.lock().unwrap().clone();
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    *f.runtime.endpoint_pause.lock().unwrap() = Some((started.clone(), release.clone()));
    let worker = f.clone();
    let task = tokio::spawn(async move {
        worker
            .owner
            .edit_settings(
                &worker.runtime,
                SettingsEdit::Patch(toml::from_str("[daemon]\ntoken = 'rotated'").unwrap()),
            )
            .await
    });
    started.notified().await;
    f.owner.persist.try_lock().unwrap_err();
    assert_eq!(f.config().await.daemon.token, "rotated");
    assert_eq!(
        Config::load(&f.cfg_path).await.unwrap().daemon.token,
        "rotated"
    );
    assert!(f.runtime.endpoint.lock().unwrap().is_empty());
    release.notify_one();
    task.await.unwrap().unwrap();
    drop(f.owner.persist.try_lock().unwrap());
    assert_eq!(*f.runtime.endpoint.lock().unwrap(), "rotated");
    assert_eq!(
        f.config().await.sessions[0].state_id,
        accepted.sessions[0].state_id
    );
    assert_eq!(*f.owner.library_revision.lock().unwrap(), stamp);
}

#[tokio::test]
async fn project_reference_commit_rejects_library_edits_without_writing_records() {
    for edit_after_prepare in [false, true] {
        let f = Fixture::new(Config {
            projects: vec![crate::config::ProjectCfg::at("old", "/tmp/rename-project")],
            library: vec![crate::config::LibraryItemCfg {
                name: "review".into(),
                project: "old".into(),
                host: true,
                text: "Review changes".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let before = f.config().await;
        let project_path = f
            .owner
            .records
            .binding
            .config
            .join("projects")
            .join(format!("{}.toml", before.projects[0].id));
        let project_bytes = std::fs::read(&project_path).unwrap();
        let library_path = f.owner.records.binding.config.join("prompts/review.toml");
        let edit = || {
            let mut item = before.library[0].clone();
            item.text = "Externally edited review instructions".into();
            std::fs::write(&library_path, toml::to_string(&item).unwrap()).unwrap();
        };
        if !edit_after_prepare {
            edit();
        }
        let prepared = f
            .owner
            .prepare(&f.runtime, ConfigMutation::ProjectReferences, |cfg| {
                cfg.projects[0].name = "new".into();
                cfg.library[0].project = "new".into();
                Ok(((), true))
            })
            .await;
        let error = if edit_after_prepare {
            let ((), prepared) = prepared.unwrap();
            edit();
            f.owner
                .commit(&f.runtime, prepared.unwrap())
                .await
                .unwrap_err()
        } else {
            prepared.err().expect("stale catalog must fail preparation")
        };
        assert!(error.to_string().contains("library changed"), "{error:#}");
        assert_eq!(std::fs::read(&project_path).unwrap(), project_bytes);
        assert_eq!(f.config().await.projects[0].name, "old");
        assert!(
            std::fs::read_to_string(&library_path)
                .unwrap()
                .contains("Externally edited")
        );
    }
}

#[tokio::test]
async fn library_only_commit_rejects_stale_revisions_before_prepare_and_commit() {
    for edit_after_prepare in [false, true] {
        let f = Fixture::new(Config {
            library: vec![crate::config::LibraryItemCfg {
                name: "review".into(),
                host: true,
                text: "Accepted instructions".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let before = f.config().await;
        let stamp = f.owner.library_revision.lock().unwrap().clone();
        let library_path = f.owner.records.binding.config.join("prompts/review.toml");
        let mut external = before.library[0].clone();
        external.text = "External instructions".into();
        let external_bytes = toml::to_string(&external).unwrap();
        if !edit_after_prepare {
            std::fs::write(&library_path, &external_bytes).unwrap();
        }
        let prepared = f
            .owner
            .prepare(&f.runtime, ConfigMutation::Library, |cfg| {
                cfg.library[0].text = "Candidate instructions".into();
                Ok(((), true))
            })
            .await;
        let error = if edit_after_prepare {
            let ((), prepared) = prepared.unwrap();
            std::fs::write(&library_path, &external_bytes).unwrap();
            f.owner
                .commit(&f.runtime, prepared.unwrap())
                .await
                .unwrap_err()
        } else {
            prepared.err().expect("stale catalog must fail preparation")
        };
        let expected = if edit_after_prepare {
            "library changed while preparing"
        } else {
            "library changed since acceptance"
        };
        assert!(error.to_string().contains(expected), "{error:#}");
        assert_eq!(
            std::fs::read_to_string(&library_path).unwrap(),
            external_bytes
        );
        assert_eq!(f.config().await.library[0].text, before.library[0].text);
        assert_eq!(f.runtime.publications.load(Ordering::Acquire), 0);
        assert_eq!(*f.owner.library_revision.lock().unwrap(), stamp);
        assert!(!f.owner.records.binding.journal().unwrap().exists());
        drop(f.owner.persist.try_lock().unwrap());

        assert!(f.owner.reload(&f.runtime).await);
        f.update_cfg(ConfigMutation::Library, |cfg| {
            cfg.library[0].text = "Retried instructions".into();
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(f.config().await.library[0].text, "Retried instructions");
        assert!(f.owner.library_is_current());
    }
}

#[tokio::test]
async fn library_only_preparation_cannot_commit_a_project_relocation() {
    let f = Fixture::new(agent_config());
    let before = f.config().await;
    let agent_path = f
        .owner
        .records
        .binding
        .data
        .join("agents")
        .join(format!("{}.toml", before.sessions[0].state_id));
    let agent_bytes = std::fs::read(&agent_path).unwrap();
    let ((), prepared) = f
        .owner
        .prepare(&f.runtime, ConfigMutation::Library, |cfg| {
            cfg.library.push(crate::config::LibraryItemCfg {
                name: "review".into(),
                host: true,
                text: "Review instructions".into(),
                ..Default::default()
            });
            Ok(((), true))
        })
        .await
        .unwrap();
    let error = f
        .owner
        .commit_project_relocation(
            &f.runtime,
            prepared.unwrap(),
            &crate::worktrees::Store::default(),
        )
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("relocation requires workspace record owner")
    );
    assert_eq!(std::fs::read(&agent_path).unwrap(), agent_bytes);
    assert!(f.config().await.library.is_empty());
    assert!(
        Config::load_library_for(&f.cfg_path)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(f.owner.records.worktrees().worktrees.is_empty());
    assert_eq!(f.runtime.publications.load(Ordering::Acquire), 0);
    assert!(!f.owner.records.binding.journal().unwrap().exists());
    drop(f.owner.persist.try_lock().unwrap());
}

#[tokio::test]
async fn timer_catalog_create_edit_prompt_mutation_and_delete_persist() {
    use crate::application::library::LibraryMutation;
    use crate::config::{LibraryItemCfg, LibraryItemKind, TimerCfg};
    let f = Fixture::new(Config::default());
    let prompt = LibraryItemCfg::named("Review").with_text("Review the project");
    let mut timer = LibraryItemCfg {
        name: "Daily review".into(),
        kind: LibraryItemKind::Timer,
        timer: Some(TimerCfg {
            enabled: false,
            action: "prompt".into(),
            trigger: "calendar".into(),
            schedule: "12:00".into(),
            timezone: "UTC".into(),
            prompt: "Review".into(),
            target: "0123456789abcdef".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    for mutation in [
        LibraryMutation::Add(prompt.clone()),
        LibraryMutation::Add(timer.clone()),
    ] {
        f.update_cfg(ConfigMutation::Library, |cfg| mutation.apply(cfg))
            .await
            .unwrap();
    }
    let timer_path = f
        .cfg_path
        .parent()
        .unwrap()
        .join("timers/Daily review.toml");
    assert!(timer_path.exists());
    let loaded = Config::load_library_for(&f.cfg_path).await.unwrap();
    assert_eq!(
        serde_json::to_value(loaded.iter().find(|i| i.name == timer.name).unwrap()).unwrap(),
        serde_json::to_value(&timer).unwrap()
    );

    timer.timer.as_mut().unwrap().schedule = "09:30".into();
    let edited_prompt = LibraryItemCfg {
        text: "Updated instructions".into(),
        ..prompt
    };
    for mutation in [
        LibraryMutation::Replace {
            name: timer.name.clone(),
            item: timer.clone(),
        },
        LibraryMutation::Replace {
            name: edited_prompt.name.clone(),
            item: edited_prompt.clone(),
        },
    ] {
        f.update_cfg(ConfigMutation::Library, |cfg| mutation.apply(cfg))
            .await
            .unwrap();
    }
    let loaded = Config::load_library_for(&f.cfg_path).await.unwrap();
    assert_eq!(
        serde_json::to_value(loaded.iter().find(|i| i.name == timer.name).unwrap()).unwrap(),
        serde_json::to_value(&timer).unwrap()
    );
    assert_eq!(
        loaded
            .iter()
            .find(|i| i.name == edited_prompt.name)
            .unwrap()
            .text,
        edited_prompt.text
    );
    f.update_cfg(ConfigMutation::Library, |cfg| {
        LibraryMutation::Remove(timer.name.clone()).apply(cfg)
    })
    .await
    .unwrap();
    assert!(!timer_path.exists());
    let loaded = Config::load_library_for(&f.cfg_path).await.unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].name, edited_prompt.name);
    assert_eq!(loaded[0].text, edited_prompt.text);
}

#[tokio::test]
async fn commits_without_root_token_rotation_leave_the_endpoint_alone() {
    let f = Fixture::new(agent_config());
    f.update_cfg(ConfigMutation::Agents, |cfg| {
        cfg.sessions[0].label = Some("renamed".into());
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(f.runtime.publications.load(Ordering::Acquire), 1);
    assert!(f.runtime.endpoint.lock().unwrap().is_empty());
}
