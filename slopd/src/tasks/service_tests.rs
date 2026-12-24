use super::*;
use std::{fs, path::PathBuf};
struct Fixture {
    root: PathBuf,
    tasks: Tasks,
}
impl Fixture {
    fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("slopd-task-records-{}", uuid::Uuid::new_v4()));
        let tasks = Tasks::load_records(&root).unwrap();
        Self { root, tasks }
    }
    fn path(&self, id: &str) -> PathBuf {
        self.root.join("tasks").join(format!("{id}.toml"))
    }
    fn create(&mut self, body: &str) -> Task {
        self.tasks
            .create("host".into(), "agent".into(), body.into())
            .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.root));
    }
}

#[test]
fn full_record_updates_preserve_siblings_extensions_and_explicit_order() {
    let mut f = Fixture::new();
    let first = f.create("first");
    let second = f.create("second");
    assert!(crate::storage_id::valid(&first.id));
    let sibling = fs::read(f.path(&second.id)).unwrap();
    let stamp = fs::metadata(f.path(&second.id))
        .unwrap()
        .modified()
        .unwrap();
    let mut text = fs::read_to_string(f.path(&first.id)).unwrap();
    text.push_str("future = 'retained'\n");
    fs::write(f.path(&first.id), text).unwrap();
    f.tasks = Tasks::load_records(&f.root).unwrap();
    f.tasks
        .update(
            "agent",
            "agent",
            &first.id,
            Status::Working,
            Some("progress".into()),
        )
        .unwrap();
    f.tasks
        .update("agent", "agent", &first.id, Status::Done, None)
        .unwrap();
    let raw: toml::Value = toml::from_str(&fs::read_to_string(f.path(&first.id)).unwrap()).unwrap();
    assert_eq!(raw["future"].as_str(), Some("retained"));
    assert!(raw.get("note").is_none());
    assert_eq!(fs::read(f.path(&second.id)).unwrap(), sibling);
    assert_eq!(
        fs::metadata(f.path(&second.id))
            .unwrap()
            .modified()
            .unwrap(),
        stamp
    );
    assert_eq!(
        Tasks::load_records(&f.root)
            .unwrap()
            .all()
            .iter()
            .map(|t| &t.id)
            .collect::<Vec<_>>(),
        [&first.id, &second.id]
    );
    assert!(!f.root.join("tasks.journal").exists());
    assert!(!f.root.join("tasks.toml").exists());
}

#[test]
fn batches_prevalidate_then_report_exact_partial_commits_and_safe_retry() {
    let mut f = Fixture::new();
    let a = f.create("a");
    let b = f.create("b");
    let c = f.create("c");
    let ids = vec![c.id.clone(), a.id.clone(), b.id.clone(), a.id.clone()];
    f.tasks
        .cancel_many("stranger", "stranger", &ids, false)
        .unwrap_err();
    let fault = crate::paths::fail_writes(&f.path(&b.id));
    let result = f.tasks.cancel_many("agent", "agent", &ids, false).unwrap();
    assert_eq!(result.committed, std::slice::from_ref(&a.id));
    assert_eq!(result.failed[0].id, b.id);
    assert_eq!(result.unattempted, std::slice::from_ref(&c.id));
    assert_eq!(f.tasks.get("agent", &b.id).unwrap().status, Status::Queued);
    drop(fault);
    let retry = f.tasks.cancel_many("agent", "agent", &ids, false).unwrap();
    assert_eq!(retry.unchanged, std::slice::from_ref(&a.id));
    assert_eq!(retry.committed, [b.id.clone(), c.id.clone()]);
    // A removal failure on the middle record leaves the last one unattempted.
    let bytes = fs::read(f.path(&b.id)).unwrap();
    fs::remove_file(f.path(&b.id)).unwrap();
    fs::create_dir(f.path(&b.id)).unwrap();
    let result = f.tasks.remove_many("host", &ids, false).unwrap();
    assert_eq!(result.committed, std::slice::from_ref(&a.id));
    assert_eq!(result.failed[0].id, b.id);
    assert_eq!(result.unattempted, std::slice::from_ref(&c.id));
    fs::remove_dir(f.path(&b.id)).unwrap();
    fs::write(f.path(&b.id), bytes).unwrap();
    let retry = f.tasks.remove_many("host", &ids, false).unwrap();
    assert_eq!(retry.absent, std::slice::from_ref(&a.id));
    assert_eq!(retry.committed, [b.id, c.id]);
    assert!(Tasks::load_records(&f.root).unwrap().all().is_empty());
}

#[test]
fn stale_worker_callbacks_never_recreate_deleted_or_reassigned_tasks() {
    let mut f = Fixture::new();
    let task = f
        .tasks
        .create_worker(
            "host".into(),
            "worker".into(),
            "body".into(),
            "host".into(),
            true,
        )
        .unwrap();
    assert!(
        f.tasks
            .fail_worker(&task.id, "different-worker", "exit".into())
            .unwrap()
            .is_none()
    );
    f.tasks.remove("host", &task.id, true).unwrap();
    assert!(
        f.tasks
            .fail_worker(&task.id, "worker", "exit".into())
            .unwrap()
            .is_none()
    );
    assert!(!f.path(&task.id).exists());
}

#[test]
fn canceled_retry_cannot_bypass_authority_or_status_prevalidation() {
    let mut f = Fixture::new();
    let a = f.create("a");
    let b = f.create("b");
    f.tasks
        .update("agent", "agent", &b.id, Status::Working, None)
        .unwrap();
    f.tasks
        .update("agent", "agent", &b.id, Status::Done, None)
        .unwrap();
    f.tasks
        .cancel_many("host", "host", &[a.id.clone(), b.id.clone()], true)
        .unwrap_err();
    assert_eq!(f.tasks.get("agent", &a.id).unwrap().status, Status::Queued);
    f.tasks
        .cancel_many("agent", "agent", std::slice::from_ref(&a.id), false)
        .unwrap();
    f.tasks
        .cancel_many("stranger", "stranger", &[a.id], false)
        .unwrap_err();
}

#[test]
fn forced_cancel_covers_working_tasks_that_are_not_workers() {
    let mut f = Fixture::new();
    let task = f.create("working");
    f.tasks
        .update("agent", "agent", &task.id, Status::Working, None)
        .unwrap();
    f.tasks
        .cancel_many("agent", "agent", std::slice::from_ref(&task.id), false)
        .unwrap_err();
    f.tasks
        .cancel_many("host", "host", std::slice::from_ref(&task.id), true)
        .unwrap();
    assert_eq!(
        f.tasks.get("agent", &task.id).unwrap().status,
        Status::Canceled
    );
}

#[test]
fn malformed_record_identity_order_and_aliases_fail_without_repair_writes() {
    let mut f = Fixture::new();
    let task = f.create("body");
    let path = f.path(&task.id);
    let text = fs::read_to_string(&path).unwrap();
    let malformed = text.replace(&task.id, "1111111111111111");
    fs::write(&path, &malformed).unwrap();
    assert!(Tasks::load_records(&f.root).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), malformed);
    fs::write(
        &path,
        text.replace("storage_order = 0", "storage_order = -1"),
    )
    .unwrap();
    assert!(Tasks::load_records(&f.root).is_err());
    fs::remove_file(&path).unwrap();
    let outside = f.root.join("outside");
    fs::write(&outside, text).unwrap();
    std::os::unix::fs::symlink(&outside, &path).unwrap();
    assert!(Tasks::load_records(&f.root).is_err());
}

#[test]
#[ignore = "storage scaling measurement; run explicitly through just daemon-test"]
fn benchmark_ten_thousand_records_and_one_hundred_targeted_deletions() {
    let mut f = Fixture::new();
    for _ in 0..10_000 {
        f.create(&"x".repeat(3072));
    }
    let start = std::time::Instant::now();
    f.tasks = Tasks::load_records(&f.root).unwrap();
    let load = start.elapsed();
    let rows = f.tasks.all();
    let sibling = fs::read(f.path(&rows[9999].id)).unwrap();
    let stamp = fs::metadata(f.path(&rows[9999].id))
        .unwrap()
        .modified()
        .unwrap();
    let ids = rows
        .iter()
        .take(100)
        .map(|t| t.id.clone())
        .collect::<Vec<_>>();
    let start = std::time::Instant::now();
    for (index, id) in ids.iter().enumerate() {
        f.tasks
            .update(
                &rows[index].to_id,
                &rows[index].to,
                id,
                Status::Working,
                Some(format!("progress {index}")),
            )
            .unwrap();
    }
    let update = start.elapsed();
    let start = std::time::Instant::now();
    let result = f.tasks.remove_many("host", &ids, true).unwrap();
    let remove = start.elapsed();
    assert_eq!(result.committed.len(), 100);
    assert!(result.failed.is_empty());
    assert_eq!(f.tasks.all().len(), 9900);
    assert_eq!(fs::read(f.path(&rows[9999].id)).unwrap(), sibling);
    assert_eq!(
        fs::metadata(f.path(&rows[9999].id))
            .unwrap()
            .modified()
            .unwrap(),
        stamp
    );
    println!(
        "TASK_RECORD_BENCH records=10000 body_bytes=3072 load_ms={:.2} update_100_ms={:.2} delete_100_ms={:.2} remaining=9900 sibling_unchanged=true",
        load.as_secs_f64() * 1000.0,
        update.as_secs_f64() * 1000.0,
        remove.as_secs_f64() * 1000.0
    );
}

#[test]
fn retired_references_and_occupied_entries_reserve_identity_without_overwrite() {
    let mut f = Fixture::new();
    let task = f.create("retained identity");
    let bytes = fs::read(f.path(&task.id)).unwrap();
    let records = &mut f.tasks.disk;
    records.put(&task, 1, false).unwrap_err();
    assert_eq!(fs::read(f.path(&task.id)).unwrap(), bytes);
    f.tasks.remove("host", &task.id, true).unwrap();
    assert!(f.tasks.reserved.contains(&task.id));
    f.tasks.reserve_references(["1111111111111111".into()]);
    assert!(f.tasks.reserved.contains("1111111111111111"));
    let path = f.path("2222222222222222");
    std::os::unix::fs::symlink(f.root.join("missing"), &path).unwrap();
    let records = &mut f.tasks.disk;
    assert!(records.occupied("2222222222222222").unwrap());
}

#[test]
fn failed_record_update_keeps_accepted_task_and_allows_retry() {
    let mut f = Fixture::new();
    let task = f.create("retry progress");
    let path = f.path(&task.id);
    let bytes = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    f.tasks
        .update(
            &task.to_id,
            &task.to,
            &task.id,
            Status::Working,
            Some("progress".into()),
        )
        .unwrap_err();
    let accepted = f.tasks.get(&task.from_id, &task.id).unwrap();
    assert_eq!(accepted.status, task.status);
    assert_eq!(accepted.note, task.note);
    assert_eq!(accepted.history, task.history);
    assert_eq!(accepted.updated_ms, task.updated_ms);
    fs::remove_dir(&path).unwrap();
    fs::write(&path, bytes).unwrap();
    f.tasks
        .update(
            &task.to_id,
            &task.to,
            &task.id,
            Status::Working,
            Some("progress".into()),
        )
        .unwrap();
    let restored = Tasks::load_records(&f.root)
        .unwrap()
        .get(&task.from_id, &task.id)
        .unwrap();
    assert_eq!(restored.status, Status::Working);
    assert_eq!(restored.note.as_deref(), Some("progress"));
    assert_eq!(restored.history.len(), 1);
}

#[test]
fn update_chain_survives_restart_status_only_updates_and_repeated_progress() {
    let mut f = Fixture::new();
    let task = f.create("original request");
    for (status, note) in [
        (Status::Accepted, None),
        (Status::Working, Some("first")),
        (Status::Working, Some("second")),
        (Status::Working, Some("second")),
        (Status::Done, None),
    ] {
        let updated = f
            .tasks
            .update("agent", "agent", &task.id, status, note.map(str::to_owned))
            .unwrap();
        let last = updated.history.last().unwrap();
        assert_eq!(last.sender, "agent");
        assert_eq!(last.status, status);
        assert_eq!(last.note.as_deref(), note);
        assert_eq!(last.timestamp_ms, updated.updated_ms);
        f.tasks = Tasks::load_records(&f.root).unwrap();
        assert_eq!(
            f.tasks.get("agent", &task.id).unwrap().history,
            updated.history
        );
    }
    let task = f.tasks.get("agent", &task.id).unwrap();
    assert_eq!(task.body, "original request");
    assert_eq!(task.note, None);
    assert_eq!(task.history.len(), 5);
    assert_eq!(task.history[1].note.as_deref(), Some("first"));
    assert_eq!(task.history[2].note.as_deref(), Some("second"));
    let before = task.history.clone();
    f.tasks
        .update(
            "stranger",
            "stranger",
            &task.id,
            Status::Failed,
            Some("forbidden".into()),
        )
        .unwrap_err();
    assert_eq!(f.tasks.get("agent", &task.id).unwrap().history, before);
}

#[test]
fn records_require_explicit_history_even_when_no_updates_exist() {
    let mut f = Fixture::new();
    let task = f.create("task without updates");
    let path = f.path(&task.id);
    let mut raw: toml::Value = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["history"].as_array().unwrap().len(), 0);
    raw.as_table_mut().unwrap().remove("history");
    fs::write(&path, toml::to_string(&raw).unwrap()).unwrap();
    assert!(Tasks::load_records(&f.root).is_err());
}

#[test]
fn cancel_and_worker_failure_append_once_without_repeating_the_latest_note() {
    let mut f = Fixture::new();
    let task = f.create("cancel me");
    f.tasks
        .update(
            "agent",
            "agent",
            &task.id,
            Status::Accepted,
            Some("accepted".into()),
        )
        .unwrap();
    for _ in 0..2 {
        f.tasks
            .cancel_many("host", "host", std::slice::from_ref(&task.id), true)
            .unwrap();
    }
    let canceled = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &task.id)
        .unwrap();
    assert_eq!(canceled.history.len(), 2);
    assert_eq!(canceled.history[1].sender, HOST);
    assert_eq!(canceled.history[1].status, Status::Canceled);
    assert_eq!(canceled.history[1].note, None);
    assert_eq!(canceled.note.as_deref(), Some("accepted"));
    let worker = f
        .tasks
        .create_worker(
            "host".into(),
            "worker".into(),
            "work".into(),
            "host".into(),
            false,
        )
        .unwrap();
    f.tasks
        .update(
            "worker",
            "worker",
            &worker.id,
            Status::Working,
            Some("started".into()),
        )
        .unwrap();
    for _ in 0..2 {
        f.tasks
            .fail_worker(&worker.id, "worker", "exited".into())
            .unwrap();
    }
    let failed = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &worker.id)
        .unwrap();
    assert_eq!(failed.history.len(), 2);
    assert_eq!(failed.history[0].note.as_deref(), Some("started"));
    assert_eq!(failed.history[1].sender, "slopd");
    assert_eq!(failed.history[1].status, Status::Failed);
    assert_eq!(failed.history[1].note.as_deref(), Some("exited"));
}

#[test]
fn supervised_cancellation_is_scoped_and_preserves_progress_note() {
    let mut f = Fixture::new();
    let task = f
        .tasks
        .create_worker(
            "parent".into(),
            "worker".into(),
            "work".into(),
            "parent".into(),
            true,
        )
        .unwrap();
    f.tasks
        .update(
            "worker",
            "worker",
            &task.id,
            Status::Working,
            Some("progress".into()),
        )
        .unwrap();
    f.tasks
        .cancel_many("parent", "parent", std::slice::from_ref(&task.id), false)
        .unwrap_err();
    f.tasks
        .cancel_supervised(
            "stranger",
            "stranger",
            std::slice::from_ref(&task.id),
            false,
            &[],
        )
        .unwrap_err();
    let result = f
        .tasks
        .cancel_supervised(
            "parent",
            "parent",
            std::slice::from_ref(&task.id),
            false,
            std::slice::from_ref(&task.id),
        )
        .unwrap();
    assert_eq!(result.committed.as_slice(), std::slice::from_ref(&task.id));
    assert_eq!(result.tasks[0].note.as_deref(), Some("progress"));
    assert_eq!(result.tasks[0].history.last().unwrap().sender, "parent");
    f.tasks
        .update("worker", "worker", &task.id, Status::Done, None)
        .unwrap_err();
    let again = f
        .tasks
        .cancel_supervised(
            "parent",
            "parent",
            std::slice::from_ref(&task.id),
            false,
            std::slice::from_ref(&task.id),
        )
        .unwrap();
    assert_eq!(again.unchanged, [task.id]);
}

#[test]
fn update_cancellation_enforces_recipient_status_and_preserves_result() {
    let mut f = Fixture::new();
    for status in [
        Status::Queued,
        Status::Accepted,
        Status::Working,
        Status::Done,
        Status::Failed,
    ] {
        let task = f.create("work");
        let before = f
            .tasks
            .update(
                "agent",
                "agent",
                &task.id,
                status,
                Some("latest result".into()),
            )
            .unwrap();
        let disk = fs::read(f.path(&task.id)).unwrap();
        f.tasks
            .update("host", "host", &task.id, Status::Canceled, None)
            .unwrap_err();
        let result = f
            .tasks
            .update("agent", "agent", &task.id, Status::Canceled, None);
        if matches!(status, Status::Queued | Status::Accepted) {
            let canceled = result.unwrap();
            assert_eq!(canceled.note, before.note);
            assert_eq!(canceled.history.len(), before.history.len() + 1);
            f.tasks
                .update("agent", "agent", &task.id, Status::Working, None)
                .unwrap_err();
            f.tasks
                .update("agent", "agent", &task.id, Status::Canceled, None)
                .unwrap_err();
            let saved = Tasks::load_records(&f.root)
                .unwrap()
                .get("agent", &task.id)
                .unwrap();
            assert_eq!(saved.note, before.note);
            assert_eq!(saved.status, Status::Canceled);
        } else {
            result.unwrap_err();
            assert_eq!(fs::read(f.path(&task.id)).unwrap(), disk);
            assert_eq!(
                f.tasks.get("agent", &task.id).unwrap().history,
                before.history
            );
        }
    }
}

#[test]
fn cancellation_write_failure_retry_and_stale_cleanup_preserve_history() {
    for single in [false, true] {
        let mut f = Fixture::new();
        let task = f.create("cancel after accepted result");
        let before = f
            .tasks
            .update(
                "agent",
                "agent",
                &task.id,
                Status::Accepted,
                Some("latest result".into()),
            )
            .unwrap();
        let path = f.path(&task.id);
        let bytes = fs::read(&path).unwrap();
        let fault = crate::paths::fail_writes(&path);
        if single {
            f.tasks
                .update(
                    "agent",
                    "agent",
                    &task.id,
                    Status::Canceled,
                    Some("cancellation reason".into()),
                )
                .unwrap_err();
        } else {
            let result = f
                .tasks
                .cancel_many("agent", "agent", std::slice::from_ref(&task.id), false)
                .unwrap();
            assert_eq!(result.failed.len(), 1);
            assert!(result.committed.is_empty());
        }
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(
            f.tasks.get("agent", &task.id).unwrap().history,
            before.history
        );
        drop(fault);
        let canceled = if single {
            f.tasks
                .update(
                    "agent",
                    "agent",
                    &task.id,
                    Status::Canceled,
                    Some("cancellation reason".into()),
                )
                .unwrap()
        } else {
            f.tasks
                .cancel_many("agent", "agent", std::slice::from_ref(&task.id), false)
                .unwrap()
                .tasks
                .remove(0)
        };
        assert_eq!(canceled.note, before.note);
        assert_eq!(canceled.history.len(), before.history.len() + 1);
        assert_eq!(
            canceled.history.last().unwrap().note.as_deref(),
            single.then_some("cancellation reason")
        );
        f.tasks = Tasks::load_records(&f.root).unwrap();
        assert_eq!(
            f.tasks.get("agent", &task.id).unwrap().history,
            canceled.history
        );
        let retry = f
            .tasks
            .cancel_many("agent", "agent", std::slice::from_ref(&task.id), false)
            .unwrap();
        assert_eq!(retry.unchanged.as_slice(), std::slice::from_ref(&task.id));
        assert_eq!(retry.tasks[0].history, canceled.history);
        for _ in 0..2 {
            f.tasks
                .remove_many("host", std::slice::from_ref(&task.id), false)
                .unwrap();
        }
        assert!(!path.exists());
    }
}

#[test]
fn recipient_single_and_bulk_cancellation_agree_for_every_status() {
    for status in [
        Status::Queued,
        Status::Accepted,
        Status::Working,
        Status::Done,
        Status::Failed,
        Status::Canceled,
    ] {
        let mut f = Fixture::new();
        let single = f.create("single");
        let bulk = f.create("bulk");
        for task in [&single, &bulk] {
            f.tasks
                .update("agent", "agent", &task.id, status, Some("result".into()))
                .unwrap();
        }
        let one = f
            .tasks
            .update("agent", "agent", &single.id, Status::Canceled, None);
        let many = f
            .tasks
            .cancel_many("agent", "agent", std::slice::from_ref(&bulk.id), false);
        if status == Status::Canceled {
            // Generic updates reject terminal cancellation; batch retries are idempotent.
            assert!(one.is_err());
            assert_eq!(
                many.unwrap().unchanged.as_slice(),
                std::slice::from_ref(&bulk.id)
            );
        } else {
            assert_eq!(one.is_ok(), many.is_ok(), "{status:?}");
            assert_eq!(
                one.is_ok(),
                matches!(status, Status::Queued | Status::Accepted)
            );
        }
        let one = f.tasks.get("agent", &single.id).unwrap();
        let many = f.tasks.get("agent", &bulk.id).unwrap();
        assert_eq!(one.status, many.status);
        assert_eq!(one.note, many.note);
        assert_eq!(one.history.len(), many.history.len());
        assert_eq!(
            one.history.last().unwrap().note,
            many.history.last().unwrap().note
        );
    }
}

#[test]
fn finished_tasks_cannot_reopen_so_worker_exit_keeps_the_result() {
    let mut f = Fixture::new();
    let worker = f
        .tasks
        .create_worker(
            "host".into(),
            "worker".into(),
            "work".into(),
            "host".into(),
            false,
        )
        .unwrap();
    f.tasks
        .update(
            "worker",
            "worker",
            &worker.id,
            Status::Done,
            Some("result".into()),
        )
        .unwrap();
    let finished = f.tasks.get("host", &worker.id).unwrap();
    for status in [Status::Queued, Status::Accepted, Status::Working] {
        let error = f
            .tasks
            .update("worker", "worker", &worker.id, status, Some("late".into()))
            .unwrap_err();
        assert!(error.to_string().contains("Task is finished"), "{error}");
    }
    assert_eq!(
        f.tasks.get("host", &worker.id).unwrap().history,
        finished.history
    );
    f.tasks
        .fail_worker(&worker.id, "worker", "exited".into())
        .unwrap();
    let kept = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &worker.id)
        .unwrap();
    assert_eq!(kept.status, Status::Done);
    assert_eq!(kept.note.as_deref(), Some("result"));
    assert_eq!(kept.history, finished.history);
    let revised = f
        .tasks
        .update(
            "worker",
            "worker",
            &worker.id,
            Status::Failed,
            Some("revised".into()),
        )
        .unwrap();
    assert_eq!(revised.status, Status::Failed);
    assert_eq!(revised.note.as_deref(), Some("revised"));
}

fn finished_worker_task(f: &mut Fixture) -> Task {
    let worker = f
        .tasks
        .create_worker(
            "host".into(),
            "worker".into(),
            "work".into(),
            "host".into(),
            true,
        )
        .unwrap();
    f.tasks
        .update(
            "worker",
            "worker",
            &worker.id,
            Status::Done,
            Some("first".into()),
        )
        .unwrap()
}

#[test]
fn followup_reopens_a_finished_task_for_a_full_worker_cycle() {
    let mut f = Fixture::new();
    let task = finished_worker_task(&mut f);
    let reopened = f
        .tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap();
    assert!(reopened.is_some());
    let open = f.tasks.get("host", &task.id).unwrap();
    assert_eq!(open.status, Status::Queued);
    assert_eq!(open.history.last().unwrap().sender, "host");
    for (status, note) in [
        (Status::Accepted, None),
        (Status::Working, Some("fixing")),
        (Status::Done, Some("second")),
    ] {
        f.tasks
            .update("worker", "worker", &task.id, status, note.map(Into::into))
            .unwrap();
    }
    let revised = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &task.id)
        .unwrap();
    assert_eq!(revised.status, Status::Done);
    assert_eq!(revised.note.as_deref(), Some("second"));
    let error = f
        .tasks
        .update("worker", "worker", &task.id, Status::Working, None)
        .unwrap_err();
    assert!(error.to_string().contains("Task is finished"), "{error}");
}

#[test]
fn worker_exit_after_an_untaken_followup_reopen_restores_the_result() {
    let mut f = Fixture::new();
    let task = finished_worker_task(&mut f);
    f.tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap();
    let reopened = f.tasks.get("host", &task.id).unwrap();
    f.tasks
        .fail_worker(&task.id, "worker", "worker session stopped".into())
        .unwrap();
    let kept = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &task.id)
        .unwrap();
    assert_eq!(kept.status, Status::Done);
    assert_eq!(
        kept.note.as_deref(),
        Some("Follow-up not answered (worker session stopped). Kept the earlier result: first")
    );
    assert_eq!(kept.history.len(), task.history.len() + 2);
    assert_eq!(kept.history[..reopened.history.len()], reopened.history[..]);
    let last = kept.history.last().unwrap();
    assert_eq!((last.sender.as_str(), last.status), ("slopd", Status::Done));
    assert!(kept.updated_ms >= reopened.updated_ms);
    f.tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap();
    f.tasks
        .update("worker", "worker", &task.id, Status::Accepted, None)
        .unwrap();
    let failed = f
        .tasks
        .fail_worker(&task.id, "worker", "worker session stopped".into())
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, Status::Failed);
}

#[test]
fn followup_reopen_leaves_open_tasks_and_checks_the_recipient() {
    let mut f = Fixture::new();
    let task = finished_worker_task(&mut f);
    assert!(
        f.tasks
            .reopen_for_followup(&task.id, "someone-else", "host")
            .is_err()
    );
    assert_eq!(f.tasks.get("host", &task.id).unwrap().status, Status::Done);
    f.tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap();
    let before = f.tasks.get("host", &task.id).unwrap();
    assert!(
        f.tasks
            .reopen_for_followup(&task.id, "worker", "host")
            .unwrap()
            .is_none()
    );
    assert_eq!(
        f.tasks.get("host", &task.id).unwrap().history,
        before.history
    );
}

#[test]
fn failed_followup_delivery_restores_the_result_unless_the_worker_moved_on() {
    let mut f = Fixture::new();
    let task = finished_worker_task(&mut f);
    let reopened = f
        .tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap()
        .unwrap();
    let queued = f.tasks.get("host", &task.id).unwrap();
    assert!(f.tasks.restore_reopened(reopened).unwrap().is_some());
    let restored = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &task.id)
        .unwrap();
    assert_eq!(restored.status, Status::Done);
    assert_eq!(restored.note.as_deref(), Some("first"));
    assert_eq!(restored.history, task.history);
    assert!(restored.updated_ms > queued.updated_ms);
    assert_eq!(
        f.tasks.get("host", &task.id).unwrap().updated_ms,
        restored.updated_ms
    );

    let reopened = f
        .tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap()
        .unwrap();
    f.tasks
        .update("worker", "worker", &task.id, Status::Accepted, None)
        .unwrap();
    assert!(f.tasks.restore_reopened(reopened).unwrap().is_none());
    assert_eq!(
        f.tasks.get("host", &task.id).unwrap().status,
        Status::Accepted
    );
}

#[test]
fn revision_moves_with_every_listed_change_and_never_repeats_after_a_reload() {
    let mut f = Fixture::new();
    let task = f.create("first");
    let created = f.tasks.revision();
    f.tasks.all();
    f.tasks
        .update("host", "host", &task.id, Status::Done, None)
        .unwrap_err();
    assert_eq!(f.tasks.revision(), created, "reads and rejections");
    f.tasks
        .update("agent", "agent", &task.id, Status::Done, None)
        .unwrap();
    let finished = f.tasks.revision();
    assert_ne!(finished, created);
    f.tasks.remove("host", &task.id, false).unwrap();
    assert_ne!(f.tasks.revision(), finished);
    f.create("second");
    // Counters restart with the process, so a reload must not reuse a revision.
    let reloaded = Tasks::load_records(&f.root).unwrap();
    assert_ne!(reloaded.revision(), f.tasks.revision());
}

/// Moves a worker task into `checking` as the finish gate does, on `runs`.
fn checking(f: &mut Fixture, note: &str, runs: &[&str]) -> Task {
    let task = f
        .tasks
        .create_worker(
            "host".into(),
            "worker".into(),
            "body".into(),
            "host".into(),
            true,
        )
        .unwrap();
    finish_round(f, &task.id, "round-1", note, runs)
}

/// The recipient's gated finish of `id`, its checks started.
fn finish_round(f: &mut Fixture, id: &str, round: &str, note: &str, runs: &[&str]) -> Task {
    let gate = super::super::Gate {
        round: round.into(),
        finish_note: note.into(),
        ..Default::default()
    };
    f.tasks
        .update_gated(
            "worker",
            "worker",
            id,
            Status::Checking,
            Some("Checks running.".into()),
            Some(gate),
            None,
        )
        .unwrap();
    let runs = runs.iter().map(|run| (*run).to_owned()).collect();
    f.tasks.set_gate_runs(id, runs).unwrap().unwrap()
}

#[test]
fn checking_task_refuses_progress_and_finish_but_lets_the_worker_fail_it() {
    let mut f = Fixture::new();
    let task = checking(&mut f, "result", &["run-1"]);
    for status in [Status::Working, Status::Done, Status::Accepted] {
        let error = f
            .tasks
            .update("worker", "worker", &task.id, status, None)
            .unwrap_err();
        assert!(error.to_string().contains("Checks are running"), "{error}");
    }
    let failed = f
        .tasks
        .update(
            "worker",
            "worker",
            &task.id,
            Status::Failed,
            Some("gave up".into()),
        )
        .unwrap();
    assert_eq!(failed.status, Status::Failed);
    // The watcher of that round finds the task gone from `checking` and changes nothing.
    let stale = GateSettle::Settle(Status::Done, "Checks passed: client.".into());
    assert!(
        f.tasks
            .settle_gate(&task.id, &["run-1".into()], stale)
            .unwrap()
            .is_none()
    );
    assert_eq!(f.tasks.get_any(&task.id).unwrap().status, Status::Failed);
}

#[test]
fn passed_gate_settles_done_with_the_kept_result_and_the_verdict() {
    let mut f = Fixture::new();
    let task = checking(&mut f, "the result", &["run-1"]);
    // A round on other runs is stale.
    let other = GateSettle::Settle(Status::Done, "x".into());
    assert!(
        f.tasks
            .settle_gate(&task.id, &["run-0".into()], other)
            .unwrap()
            .is_none()
    );
    let verdict = GateSettle::Settle(Status::Done, "Checks passed: client (3s).".into());
    let done = f
        .tasks
        .settle_gate(&task.id, &["run-1".into()], verdict)
        .unwrap()
        .unwrap();
    assert_eq!(done.status, Status::Done);
    assert_eq!(
        done.note.as_deref(),
        Some("the result\n\nChecks passed: client (3s).")
    );
    assert!(done.gate.unwrap().runs.is_empty());
}

#[test]
fn failed_round_returns_to_working_with_one_more_attempt_that_survives_a_reload() {
    let mut f = Fixture::new();
    let task = checking(&mut f, "result", &["run-1"]);
    let retry = GateSettle::Retry {
        note: "Checks failed (attempt 1 of 2): client exit 1.".into(),
        hand_back: "Checks failed. Fix it.".into(),
    };
    let working = f
        .tasks
        .settle_gate(&task.id, &["run-1".into()], retry)
        .unwrap()
        .unwrap();
    assert_eq!(working.status, Status::Working);
    assert_eq!(working.gate.as_ref().unwrap().attempts, 1);
    // Until the worker has the failure, a daemon restart must find it.
    let pending = |f: &Fixture| {
        let reloaded = Tasks::load_records(&f.root).unwrap();
        reloaded.get_any(&task.id).unwrap().gate.unwrap().hand_back
    };
    assert_eq!(pending(&f), "Checks failed. Fix it.");
    f.tasks.handed_back(&task.id, "round-2").unwrap();
    assert_eq!(pending(&f), "Checks failed. Fix it.", "another round's");
    f.tasks.handed_back(&task.id, "round-1").unwrap();
    assert_eq!(pending(&f), "");
    // The worker can report again, and the attempts outlive a daemon restart.
    f.tasks
        .update(
            "worker",
            "worker",
            &task.id,
            Status::Working,
            Some("fixing".into()),
        )
        .unwrap();
    let reloaded = Tasks::load_records(&f.root).unwrap();
    let gate = reloaded.get_any(&task.id).unwrap().gate.unwrap();
    assert_eq!(gate.attempts, 1);
    assert_eq!(gate.finish_note, "result");
}

/// A follow-up starts the attempts again, so two finishes can both fail as attempt 1.
#[test]
fn a_late_delivery_leaves_the_next_finishs_first_failure_pending() {
    let mut f = Fixture::new();
    let retry = |text: &str| GateSettle::Retry {
        note: "Checks failed (attempt 1 of 2).".into(),
        hand_back: text.into(),
    };
    let task = checking(&mut f, "first", &["run-1"]);
    let id = task.id.as_str();
    let failed = f
        .tasks
        .settle_gate(id, &["run-1".into()], retry("The first failure."))
        .unwrap()
        .unwrap();
    assert!(failed.owes_hand_back("round-1"));
    // The worker finishes by itself before the failure reaches it, then gets a follow-up.
    f.tasks
        .update("worker", "worker", id, Status::Done, Some("done".into()))
        .unwrap();
    f.tasks
        .reopen_for_followup(id, "worker", "host")
        .unwrap()
        .unwrap();
    assert!(!f.tasks.get_any(id).unwrap().owes_hand_back("round-1"));
    finish_round(&mut f, id, "round-2", "second", &["run-2"]);
    f.tasks
        .settle_gate(id, &["run-2".into()], retry("The second failure."))
        .unwrap()
        .unwrap();
    f.tasks.handed_back(id, "round-1").unwrap();
    let reloaded = Tasks::load_records(&f.root).unwrap().get_any(id).unwrap();
    assert!(reloaded.owes_hand_back("round-2"));
    let gate = reloaded.gate.unwrap();
    assert_eq!(gate.attempts, 1);
    assert_eq!(gate.hand_back, "The second failure.");
}

#[test]
fn worker_exit_while_checking_leaves_the_round_to_settle() {
    let mut f = Fixture::new();
    let task = checking(&mut f, "result", &["run-1"]);
    assert!(
        f.tasks
            .fail_worker(&task.id, "worker", "worker session stopped".into())
            .unwrap()
            .is_none()
    );
    let kept = f.tasks.get_any(&task.id).unwrap();
    assert_eq!(kept.status, Status::Checking);
    assert!(kept.gate.unwrap().worker_exited);
    // A supervisor may still cancel the round.
    let ids = std::slice::from_ref(&task.id);
    let canceled = f
        .tasks
        .cancel_supervised("host", "host", ids, false, ids)
        .unwrap();
    assert_eq!(canceled.committed, std::slice::from_ref(&task.id));
}

#[test]
fn a_reopened_task_drops_the_previous_finishs_fields_and_verdict() {
    let mut f = Fixture::new();
    let worker = f
        .tasks
        .create_worker(
            "host".into(),
            "worker".into(),
            "work".into(),
            "host".into(),
            true,
        )
        .unwrap();
    let fields =
        result::Fields::from([("verdict".to_owned(), result::FieldValue::Text("ok".into()))]);
    let gate = Gate {
        passed: true,
        attempts: 1,
        ..Gate::default()
    };
    f.tasks
        .update_gated(
            "worker",
            "worker",
            &worker.id,
            Status::Done,
            None,
            Some(gate),
            Some(fields),
        )
        .unwrap();
    let handle = f
        .tasks
        .reopen_for_followup(&worker.id, "worker", "host")
        .unwrap()
        .unwrap();
    let reopened = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &worker.id)
        .unwrap();
    assert_eq!(reopened.fields, None);
    let gate = reopened.gate.unwrap();
    assert!(!gate.passed);
    // The next finish has all the gate's retries.
    assert_eq!(gate.attempts, 0);
    // A failed delivery restores the finish as it was.
    assert!(f.tasks.restore_reopened(handle).unwrap().is_some());
    let restored = f.tasks.get("host", &worker.id).unwrap();
    assert_eq!(restored.status, Status::Done);
    assert!(restored.fields.is_some());
    let gate = restored.gate.unwrap();
    assert!(gate.passed);
    assert_eq!(gate.attempts, 1);
}

#[test]
fn an_untaken_reopen_restores_the_previous_fields_and_verdict_after_a_reload() {
    let mut f = Fixture::new();
    let worker = f
        .tasks
        .create_worker(
            "host".into(),
            "worker".into(),
            "work".into(),
            "host".into(),
            true,
        )
        .unwrap();
    let fields =
        result::Fields::from([("verdict".to_owned(), result::FieldValue::Text("ok".into()))]);
    let gate = Gate {
        passed: true,
        attempts: 1,
        ..Gate::default()
    };
    f.tasks
        .update_gated(
            "worker",
            "worker",
            &worker.id,
            Status::Done,
            Some("first".into()),
            Some(gate),
            Some(fields.clone()),
        )
        .unwrap();
    f.tasks
        .reopen_for_followup(&worker.id, "worker", "host")
        .unwrap()
        .unwrap();
    // The daemon restarts while the follow-up is untaken; then the worker exits.
    let mut reloaded = Tasks::load_records(&f.root).unwrap();
    let reopened = reloaded.get("host", &worker.id).unwrap();
    assert_eq!(reopened.fields, None);
    let gate = reopened.gate.unwrap();
    assert!(!gate.passed);
    assert_eq!(gate.attempts, 0);
    reloaded
        .fail_worker(&worker.id, "worker", "worker session stopped".into())
        .unwrap();
    let kept = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &worker.id)
        .unwrap();
    assert_eq!(kept.status, Status::Done);
    assert_eq!(kept.fields, Some(fields));
    let gate = kept.gate.unwrap();
    assert!(gate.passed);
    assert_eq!(gate.attempts, 1);
    assert_eq!(kept.set_aside, None);

    // A follow-up the worker took leaves nothing set aside to restore.
    let mut tasks = Tasks::load_records(&f.root).unwrap();
    tasks
        .reopen_for_followup(&worker.id, "worker", "host")
        .unwrap()
        .unwrap();
    let accepted = tasks
        .update("worker", "worker", &worker.id, Status::Accepted, None)
        .unwrap();
    assert_eq!((accepted.fields, accepted.set_aside), (None, None));
}

#[test]
fn a_gate_failures_reason_is_set_aside_by_a_reopen_and_restored_after_a_reload() {
    let mut f = Fixture::new();
    let task = checking(&mut f, "Built it.", &["run-1"]);
    let verdict = "Checks did not run: the worktree is relocating.\nmore detail";
    let settle = GateSettle::Settle(Status::Failed, verdict.into());
    let failed = f
        .tasks
        .settle_gate(&task.id, &["run-1".into()], settle)
        .unwrap()
        .unwrap();
    let reason = "Checks did not run: the worktree is relocating.";
    assert_eq!(failed.gate.unwrap().reason, reason);
    f.tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap()
        .unwrap();
    // The reopened task carries no verdict of its own; the earlier one waits, persisted.
    let mut reloaded = Tasks::load_records(&f.root).unwrap();
    let reopened = reloaded.get("host", &task.id).unwrap();
    assert_eq!(reopened.gate.unwrap().reason, "");
    assert_eq!(reopened.set_aside.unwrap().reason, reason);
    reloaded
        .fail_worker(&task.id, "worker", "worker session stopped".into())
        .unwrap();
    let kept = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &task.id)
        .unwrap();
    assert_eq!(kept.status, Status::Failed);
    assert!(kept.note.unwrap().starts_with("Follow-up not answered"));
    assert_eq!(kept.gate.unwrap().reason, reason);
}

#[test]
fn a_followup_ends_the_round_of_a_checking_task() {
    let mut f = Fixture::new();
    let task = checking(&mut f, "Built it.", &["run-1"]);
    f.tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap()
        .unwrap();
    let reopened = f.tasks.get("host", &task.id).unwrap();
    assert_eq!(reopened.status, Status::Queued);
    assert!(reopened.gate.unwrap().runs.is_empty());
    // The checks of the earlier finish pass late: they say nothing about the follow-up.
    let passed = GateSettle::Passed("Checks passed: client.".into());
    let late = f.tasks.settle_gate(&task.id, &["run-1".into()], passed);
    assert!(late.unwrap().is_none());
    // The worker takes the follow-up, and its next finish is gated as any other.
    f.tasks
        .update("worker", "worker", &task.id, Status::Accepted, None)
        .unwrap();
    finish_round(&mut f, &task.id, "round-2", "Built more.", &["run-2"]);
    let passed = GateSettle::Passed("Checks passed: client.".into());
    let done = f
        .tasks
        .settle_gate(&task.id, &["run-2".into()], passed)
        .unwrap()
        .unwrap();
    assert_eq!(
        done.note.as_deref(),
        Some("Built more.\n\nChecks passed: client.")
    );
}

#[test]
fn an_undelivered_followup_puts_a_checking_task_back() {
    let mut f = Fixture::new();
    let task = checking(&mut f, "Built it.", &["run-1"]);
    let failed = GateSettle::Retry {
        note: "Checks failed.".into(),
        hand_back: "Fix it.".into(),
    };
    f.tasks
        .settle_gate(&task.id, &["run-1".into()], failed)
        .unwrap()
        .unwrap();
    let gate = super::super::Gate {
        round: "round-2".into(),
        attempts: 1,
        finish_note: "Built it.".into(),
        ..Default::default()
    };
    f.tasks
        .update_gated(
            "worker",
            "worker",
            &task.id,
            Status::Checking,
            None,
            Some(gate.clone()),
            None,
        )
        .unwrap();
    let runs = vec!["run-2".to_owned()];
    let task = f.tasks.set_gate_runs(&task.id, runs.clone()).unwrap();
    let task = task.unwrap();
    let reopened = f
        .tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap()
        .unwrap();
    assert_eq!(reopened.ended_runs(), runs);
    let restored = f.tasks.restore_reopened(reopened).unwrap().unwrap();
    assert_eq!(
        (restored.status, restored.history),
        (Status::Checking, task.history)
    );
    // The same finish, on a round of its own that has no runs yet.
    let now = restored.gate.unwrap();
    assert!(!["", "round-2"].contains(&now.round.as_str()), "{now:?}");
    let expected = super::super::Gate {
        round: now.round.clone(),
        ..gate
    };
    assert_eq!(now, expected);
    // The ended round's watcher settles nothing before the new round's runs start.
    let passed = GateSettle::Passed("Checks passed: client.".into());
    assert!(
        f.tasks
            .settle_gate(&task.id, &runs, passed)
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_worker_exit_after_an_untaken_followup_to_a_checking_task_reports_it_unchecked() {
    let mut f = Fixture::new();
    let task = checking(&mut f, "Built it.", &["run-1"]);
    f.tasks
        .reopen_for_followup(&task.id, "worker", "host")
        .unwrap()
        .unwrap();
    f.tasks
        .fail_worker(&task.id, "worker", "worker session stopped".into())
        .unwrap();
    let failed = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &task.id)
        .unwrap();
    assert_eq!(failed.status, Status::Failed);
    let verdict = "Follow-up not answered (worker session stopped). \
                   It stopped the earlier result's checks.";
    assert_eq!(failed.note.unwrap(), format!("Built it.\n\n{verdict}"));
    let gate = failed.gate.unwrap();
    assert_eq!((gate.passed, gate.reason.as_str()), (false, verdict));
}

#[test]
fn only_the_sender_holds_a_task_to_the_gate_and_a_reopen_keeps_the_hold() {
    let mut f = Fixture::new();
    let task = f.create("work");
    let error = f.tasks.hold_gate(&task.id, "agent").unwrap_err();
    assert!(error.to_string().contains("Only the sender"), "{error}");
    f.tasks
        .update("agent", "agent", &task.id, Status::Done, None)
        .unwrap();
    // A finished task is held before the follow-up reopens it; the reopen keeps the hold.
    assert!(f.tasks.hold_gate(&task.id, "host").unwrap().hold_gate);
    assert!(f.tasks.hold_gate(&task.id, "host").unwrap().hold_gate);
    f.tasks
        .reopen_for_followup(&task.id, "agent", "host")
        .unwrap()
        .unwrap();
    let reopened = Tasks::load_records(&f.root)
        .unwrap()
        .get("host", &task.id)
        .unwrap();
    assert_eq!(
        (reopened.status, reopened.hold_gate),
        (Status::Queued, true)
    );

    let canceled = f.create("other work");
    let ids = [canceled.id.clone()];
    let result = f
        .tasks
        .cancel_supervised("host", "host", &ids, false, &ids)
        .unwrap();
    assert!(result.failed.is_empty());
    let error = f.tasks.hold_gate(&canceled.id, "host").unwrap_err();
    assert!(error.to_string().contains("canceled"), "{error}");
}
