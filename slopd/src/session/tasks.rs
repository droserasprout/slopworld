//! Session/task integration: participant identity and worker references.
use super::*;
#[cfg(test)]
use crate::tasks::Status;
use crate::tasks::{Participant, Task, TaskOptions, WorkerTask};

impl SessionRuntime {
    #[cfg(test)]
    pub(crate) async fn create_task_owned(
        &self,
        from: Participant,
        to: Participant,
        body: String,
        worker: Option<WorkerTask>,
    ) -> Result<Task> {
        self.create_task_with(from, to, body, worker, TaskOptions::default())
            .await
    }

    /// `create_task_owned` with a declared result and a held finish gate.
    pub(crate) async fn create_task_with(
        &self,
        from: Participant,
        to: Participant,
        body: String,
        worker: Option<WorkerTask>,
        options: TaskOptions,
    ) -> Result<Task> {
        let mut reserved: Vec<_> = self
            .config_authority
            .read_config()
            .await
            .sessions
            .iter()
            .map(|s| s.task_id.clone())
            .collect();
        reserved.extend(
            self.live
                .read()
                .await
                .values()
                .map(|live| live.cfg.task_id.clone()),
        );
        self.task_store()
            .create_owned_async(from, to, body, worker, reserved, options)
            .await
    }

    /// Call under the session boundary, after transport authorization.
    pub(crate) async fn task_participant(&self, name: &str) -> Result<Participant> {
        // A flow run is no session: its label is its identity (`flow:NAME#RUN`), which no
        // session name can take, so an agent cannot pass for a run.
        let identity = if name == crate::tasks::HOST
            || crate::flows::events::Actor::run_label(name).is_some()
        {
            name.to_string()
        } else {
            let session = self
                .session_cfg(name)
                .await
                .context("task session no longer exists")?;
            anyhow::ensure!(
                !session.state_id.is_empty(),
                "task session has no stable identity"
            );
            session.state_id
        };
        Ok(Participant {
            name: name.to_string(),
            identity,
        })
    }
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
