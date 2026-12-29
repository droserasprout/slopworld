//! Full task records with exclusive creation, atomic replacement and targeted
//! retirement. Runs only on the blocking owner. No journal, polling or disk index.
use super::Task;
use crate::storage::document::preserve;
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub(super) struct Records {
    directory: PathBuf,
    documents: HashMap<String, toml::Value>,
}
impl Records {
    pub(super) fn load(data: &Path) -> Result<(Self, Vec<(u64, Task)>)> {
        let directory = crate::paths::normalize(data)?.join("tasks");
        ensure!(
            crate::paths::normalize(&directory)? == directory,
            "task directory aliases another path"
        );
        let mut store = Self {
            directory,
            documents: HashMap::new(),
        };
        let mut paths =
            crate::paths::read_sorted_dir(&store.directory, Err).context("reading task records")?;
        paths.retain(|path| path.extension().is_some_and(|ext| ext == "toml"));
        let mut values = Vec::new();
        for path in paths {
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .context("invalid task filename")?;
            ensure!(store.path(id)? == path, "invalid task target");
            let raw: toml::Value = toml::from_str(&fs::read_to_string(&path)?)
                .with_context(|| format!("decoding {}", path.display()))?;
            let task: Task = raw.clone().try_into()?;
            ensure!(task.id == id, "task filename/content identity mismatch");
            ensure!(
                !task.from.trim().is_empty()
                    && !task.to.trim().is_empty()
                    && !task.from_id.is_empty()
                    && !task.to_id.is_empty()
                    && !task.body.trim().is_empty(),
                "invalid task participants or body"
            );
            let order = raw
                .get("storage_order")
                .and_then(toml::Value::as_integer)
                .context("missing task storage_order")?;
            ensure!((0..i64::MAX).contains(&order), "invalid task storage_order");
            values.push((u64::try_from(order)?, task));
            store.documents.insert(id.into(), raw);
        }
        Ok((store, values))
    }
    fn path(&self, id: &str) -> Result<PathBuf> {
        ensure!(crate::storage_id::valid(id), "invalid task identity");
        let path = self.directory.join(format!("{id}.toml"));
        ensure!(
            crate::paths::normalize(&path)? == path,
            "task record aliases another path"
        );
        Ok(path)
    }
    pub(super) fn occupied(&self, id: &str) -> Result<bool> {
        ensure!(crate::storage_id::valid(id), "invalid task identity");
        ensure!(
            crate::paths::normalize(&self.directory)? == self.directory,
            "task directory aliases another path"
        );
        // Every occupied directory entry reserves the ID, including a dangling
        // symlink. Creation/replacement still validates its exact destination.
        match fs::symlink_metadata(self.directory.join(format!("{id}.toml"))) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
    pub(super) fn put(&mut self, task: &Task, order: u64, exists: bool) -> Result<()> {
        let old = self.documents.get(&task.id);
        let mut raw = crate::storage::document::prepare(
            task,
            i64::try_from(order)?,
            old,
            &[
                "id",
                "from",
                "to",
                "from_id",
                "to_id",
                "body",
                "status",
                "note",
                "history",
                "created_ms",
                "updated_ms",
                "worker",
                "gate",
                "result",
                "fields",
                "hold_gate",
                "project_id",
                "turn",
                "set_aside",
                "storage_order",
            ],
        )?;
        if let Some(worker) = raw.get_mut("worker") {
            preserve(
                worker,
                old.and_then(|old| old.get("worker")),
                &["session", "parent", "durable"],
            );
        }
        let text = toml::to_string_pretty(&raw)?;
        let path = self.path(&task.id)?;
        if exists {
            crate::paths::write_atomic(&path, &text)?;
        } else {
            crate::paths::create_atomic(&path, &text)?;
        }
        #[cfg(test)]
        pause::reached(&self.directory);
        self.documents.insert(task.id.clone(), raw);
        Ok(())
    }
    pub(super) fn retire(&mut self, id: &str) -> Result<()> {
        match fs::remove_file(self.path(id)?) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        self.documents.remove(id);
        Ok(())
    }
}

/// Test hook: hold one record write after its file is synced and before it returns, as a
/// stalled disk would, so a test can observe readers while the writer is inside `put`.
#[cfg(test)]
pub(crate) mod pause {
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender};

    type Armed = (PathBuf, Sender<()>, Receiver<()>);
    static ARMED: Mutex<Vec<Armed>> = Mutex::new(Vec::new());

    /// Arm a one-shot pause for the next write under `directory` (the store's data
    /// directory). Returns (entered, release): the write reports on `entered`, then waits
    /// for `release` or for it to be dropped.
    pub(crate) fn arm(directory: &Path) -> (Receiver<()>, Sender<()>) {
        let directory = crate::paths::normalize(directory).unwrap().join("tasks");
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        ARMED
            .lock()
            .unwrap()
            .push((directory, entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    pub(super) fn reached(directory: &Path) {
        let armed = {
            let mut armed = ARMED.lock().unwrap_or_else(|error| error.into_inner());
            let found = armed.iter().position(|(path, ..)| path == directory);
            found.map(|index| armed.remove(index))
        };
        if let Some((_, entered, release)) = armed {
            entered.send(()).unwrap_or_default();
            release.recv().unwrap_or_default();
        }
    }
}
