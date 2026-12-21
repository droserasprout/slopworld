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

    /// `create_task_owned` with a declared result and a held finish gate. The task's project
    /// is fixed here: each participant's project the caller did not name is its session's now.
    pub(crate) async fn create_task_with(
        &self,
        from: Participant,
        to: Participant,
        body: String,
        worker: Option<WorkerTask>,
        mut options: TaskOptions,
    ) -> Result<Task> {
        let projects = &mut options.projects;
        if projects.recipient.is_empty() {
            projects.recipient = self
                .participant_project(&to.identity)
                .await
                .unwrap_or_default();
        }
        if projects.recipient.is_empty() && projects.sender.is_empty() {
            projects.sender = self
                .participant_project(&from.identity)
                .await
                .unwrap_or_default();
        }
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

    /// The project ID of the session with this stable identity, empty for one in no
    /// project; `None` when no session has it (the host, a flow run, a session that is gone).
    pub(crate) async fn participant_project(&self, identity: &str) -> Option<String> {
        let session = self.session_cfg_by_identity(identity).await?;
        let project = self
            .config_authority
            .read_config()
            .await
            .project(&session.project)
            .map(|project| project.id.clone());
        Some(project.unwrap_or_default())
    }

    /// A task's sender or recipient: the host or a session. Call under the session
    /// boundary, after transport authorization.
    pub(crate) async fn task_participant(&self, name: &str) -> Result<Participant> {
        let identity = if name == crate::tasks::HOST {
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

    /// A sender acting on its own tasks, which may also be a flow run: the executor sends,
    /// spawns and follows up as `flow:NAME#RUN`, the run's identity, which no session name
    /// can take. Never a recipient: tasks go to sessions and the host only.
    pub(crate) async fn sender_participant(&self, name: &str) -> Result<Participant> {
        if crate::flows::events::Actor::run_label(name).is_some() {
            return Ok(Participant {
                name: name.to_string(),
                identity: name.to_string(),
            });
        }
        self.task_participant(name).await
    }
}

#[cfg(test)]
#[path = "tasks_tests.rs"]
mod tests;
