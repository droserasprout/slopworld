//! Session and task changes that become notifications. Read under the live lock, raised
//! after it is released. `application::notifications` owns channels, persistence and
//! publication; the frame commit, activity decay, pane exit and task updates report here.

use super::{Live, SessionRole, SessionRuntime, State};
use crate::application::notifications::{NotificationDraft, NotificationKind};

/// A live-state change worth telling the user about, taken out of the live lock.
#[derive(Debug)]
pub(super) enum SessionNotice {
    TurnEnded {
        name: String,
        label: String,
        worked_ms: u64,
    },
    NeedsInput {
        name: String,
        label: String,
        detail: String,
    },
}

fn is_agent(l: &Live) -> bool {
    matches!(l.role, SessionRole::Agent(_))
}

/// A worker another agent spawned. Its turns end in a task that goes back to that agent,
/// as task notices between agents do; the user hears through the parent's own turn end.
fn agent_spawned(l: &Live) -> bool {
    !l.cfg.parent_id.is_empty() && l.cfg.parent_id != crate::tasks::HOST
}

fn label(name: &str, l: &Live) -> String {
    l.cfg
        .label
        .as_deref()
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .unwrap_or(name)
        .to_owned()
}

impl SessionNotice {
    /// An agent going from Working to Idle. Call before `set_state` replaces `state_since`.
    pub(super) fn turn_end(name: &str, l: &Live, next: State) -> Option<Self> {
        let turn_ended = l.state == State::Working && next == State::Idle;
        (is_agent(l) && !agent_spawned(l) && turn_ended).then(|| {
            Self::TurnEnded {
                name: name.to_owned(),
                label: label(name, l),
                // Idle is declared after a quiet interval; the last change ends the turn.
                worked_ms: l.last_change.saturating_sub(l.state_since),
            }
        })
    }

    /// A newly latched bell on an agent: it usually asks for input or permission.
    /// Agent-spawned workers raise it too: their parent cannot answer a permission prompt.
    pub(super) fn bell(name: &str, l: &Live) -> Option<Self> {
        is_agent(l).then(|| Self::NeedsInput {
            name: name.to_owned(),
            label: label(name, l),
            detail: l
                .screen
                .as_ref()
                .map(|screen| screen.title.trim().to_owned())
                .unwrap_or_default(),
        })
    }
}

/// `1h 5m`, `2m 10s`, `40s`.
fn duration(ms: u64) -> String {
    let secs = ms / 1000;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    match (h, m) {
        (0, 0) => format!("{s}s"),
        (0, _) => format!("{m}m {s}s"),
        _ => format!("{h}h {m}m"),
    }
}

/// Lines of the dead pane's output a notice quotes, and their total length: the body fits
/// the client's 160-character notice.
const DIED_TAIL_LINES: usize = 3;
const DIED_TAIL_CHARS: usize = 120;

/// `Exit status 1 · <last output lines>`. The client shows notice bodies on one line.
fn died_body(reason: &str, screen: Option<&[String]>) -> String {
    let reason = match reason
        .strip_prefix("exit status ")
        .and_then(|rest| rest.split_once(", signal "))
    {
        Some((_, signal)) if !signal.is_empty() => format!("Killed by signal {signal}"),
        Some((status, _)) => format!("Exit status {status}"),
        None => reason.to_owned(),
    };
    let lines: Vec<String> = screen
        .unwrap_or_default()
        .iter()
        .map(|line| {
            anstream::adapter::strip_str(line)
                .to_string()
                .trim()
                .to_owned()
        })
        // tmux writes its own exit line into a pane that remains on exit.
        .filter(|line| !line.is_empty() && !line.starts_with("Pane is dead ("))
        .collect();
    let tail = lines
        .iter()
        .skip(lines.len().saturating_sub(DIED_TAIL_LINES))
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" · ");
    if tail.is_empty() {
        return reason;
    }
    let tail = match tail.char_indices().nth(DIED_TAIL_CHARS) {
        // Keep the end: the last line is the likeliest to say what went wrong.
        Some(_) => {
            let skip = tail.chars().count() - (DIED_TAIL_CHARS - 1);
            format!("…{}", tail.chars().skip(skip).collect::<String>())
        }
        None => tail,
    };
    format!("{reason} · {tail}")
}

impl SessionRuntime {
    pub(super) async fn raise_session_notice(&self, notice: SessionNotice) {
        let draft = match notice {
            SessionNotice::TurnEnded {
                name,
                label,
                worked_ms,
            } => {
                let min_secs = self
                    .config_authority
                    .read_config()
                    .await
                    .daemon
                    .notifications
                    .min_work_secs;
                if worked_ms < min_secs.saturating_mul(1000) {
                    return;
                }
                NotificationDraft {
                    kind: NotificationKind::TurnEnded,
                    session: name,
                    title: format!("{label} finished"),
                    body: format!("Worked for {}", duration(worked_ms)),
                    task_id: String::new(),
                    decision: None,
                }
            }
            SessionNotice::NeedsInput {
                name,
                label,
                detail,
            } => NotificationDraft {
                kind: NotificationKind::NeedsInput,
                session: name,
                title: format!("{label} needs input"),
                body: detail,
                task_id: String::new(),
                decision: None,
            },
        };
        self.notify(draft).await;
    }

    /// Keys or a paste from a client reached the session: whatever it rang for is being
    /// answered, so its needs-input alert resolves and the next bell rings anew.
    pub(crate) async fn input_reached(self: &std::sync::Arc<Self>, name: &str) {
        self.notifications
            .clear_kinds(name, &[NotificationKind::NeedsInput]);
        // Read first: this runs on every keystroke, and the bell is rarely latched.
        let rung = self.live.read().await.get(name).is_some_and(|l| l.bell);
        if rung {
            self.clear_bell(name).await;
        }
    }

    /// An agent's process ended without a stop request. `screen` is the dead pane's last
    /// capture: its final lines usually say why.
    pub(super) async fn notify_session_died(
        &self,
        name: &str,
        label: Option<&str>,
        reason: &str,
        screen: Option<&[String]>,
    ) {
        let label = label
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .unwrap_or(name);
        self.notify(NotificationDraft {
            kind: NotificationKind::SessionDied,
            session: name.to_owned(),
            title: format!("{label} exited"),
            body: died_body(reason, screen),
            task_id: String::new(),
            decision: None,
        })
        .await;
    }

    /// A finished or failed task the user sent. Tasks between agents stay with them.
    pub(crate) async fn notify_task(&self, task: &crate::tasks::Task) {
        use crate::tasks::Status;
        let kind = match task.status {
            Status::Done => NotificationKind::TaskDone,
            Status::Failed => NotificationKind::TaskFailed,
            _ => return,
        };
        if task.from_id != crate::tasks::HOST {
            return;
        }
        let session = task
            .worker
            .as_ref()
            .map_or_else(|| task.to.clone(), |worker| worker.session.clone());
        let verb = if kind == NotificationKind::TaskDone {
            "finished"
        } else {
            "failed"
        };
        let summary = task.body.lines().next().unwrap_or_default().trim();
        let note = task.note.as_deref().map(str::trim).unwrap_or_default();
        self.notify(NotificationDraft {
            kind,
            session,
            title: format!("{} {verb} a task", task.to),
            body: if note.is_empty() {
                summary.to_owned()
            } else {
                note.to_owned()
            },
            task_id: task.id.clone(),
            decision: None,
        })
        .await;
    }
}

#[cfg(test)]
#[path = "notices_tests.rs"]
mod tests;
