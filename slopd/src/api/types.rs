use serde::Deserialize;

fn durable_default() -> bool {
    true
}

#[derive(Deserialize)]
pub(crate) struct CreateTaskReq {
    pub(crate) to: String,
    pub(crate) body: String,
    /// Declared structured result fields.
    #[serde(default)]
    pub(crate) result: Vec<TaskResultField>,
}

/// One declared result field as the wire carries it; `kind` is `text`, `int`, `bool` or
/// `choice` (with `choices`).
#[derive(Deserialize)]
pub(crate) struct TaskResultField {
    pub(crate) name: String,
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) choices: Vec<String>,
}

impl TaskResultField {
    /// The declaration the task store keeps, refused naming the field when malformed.
    pub(crate) fn declared(
        fields: Vec<Self>,
    ) -> anyhow::Result<Vec<crate::tasks::result::ResultField>> {
        let fields = fields
            .into_iter()
            .map(|field| {
                Ok(crate::tasks::result::ResultField {
                    kind: crate::tasks::result::FieldKind::parse(&field.kind)
                        .map_err(|error| anyhow::anyhow!("result field {}: {error}", field.name))?,
                    name: field.name,
                    choices: field.choices,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        crate::tasks::result::validate_declaration(&fields)?;
        Ok(fields)
    }
}

#[derive(Deserialize)]
pub(crate) struct SpawnWorkerReq {
    pub(crate) card_text: Option<String>,
    /// Optional exact session name; empty selects automatic naming.
    #[serde(default)]
    pub(crate) name: String,
    /// The project context for the new worker. Scoped callers may use only their own project.
    #[serde(default)]
    pub(crate) project: String,
    /// Qualified identity from the daemon's spawnable-template catalog.
    pub(crate) template: String,
    pub(crate) body: String,
    #[serde(default = "durable_default")]
    pub(crate) durable: bool,
    #[serde(default)]
    pub(crate) worktree: String,
    #[serde(default)]
    pub(crate) new_worktree: bool,
    #[serde(default)]
    pub(crate) base: String,
    #[serde(default)]
    pub(crate) worktree_name: String,
    /// Declared structured result fields of the worker's task.
    #[serde(default)]
    pub(crate) result: Vec<TaskResultField>,
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct SpawnableTemplatesQuery {
    /// Root callers may select a project context. Agents default to their own project.
    #[serde(default)]
    pub(crate) project: String,
}

#[derive(Deserialize)]
pub(crate) struct UpdateTaskReq {
    pub(crate) status: crate::tasks::Status,
    #[serde(default)]
    pub(crate) note: Option<String>,
    /// Why a finish skips the finish gate.
    #[serde(default)]
    pub(crate) skip_checks: Option<String>,
    /// A finish's structured values as given, parsed against the declared result.
    #[serde(default)]
    pub(crate) fields: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub(crate) struct ListTasksQuery {
    /// Root callers may ask for the complete task board. The default remains the caller's
    /// mailbox so agent and CLI inboxes do not learn about unrelated work.
    #[serde(default)]
    pub(crate) all: bool,
    /// A revision from an earlier complete list; an equal one answers `unchanged`.
    #[serde(default)]
    pub(crate) since: Option<String>,
    /// With `all`, list rows only: each body on one line and cut, without notes or
    /// histories. A mailbox is always whole.
    #[serde(default)]
    pub(crate) summary: bool,
    /// Narrow the caller's mailbox to the tasks it sent or received, matched by identity.
    /// Clients cannot match the `from`/`to` labels: they are fixed at creation and go
    /// stale when a participant is renamed.
    #[serde(default)]
    pub(crate) direction: Option<TaskDirection>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TaskDirection {
    Sent,
    Received,
}

#[derive(Deserialize)]
pub(crate) struct PruneTasksQuery {
    /// Every finished task in the store rather than the caller's own. Root-only: it reaches
    /// mailboxes the caller is not party to.
    #[serde(default)]
    pub(crate) all: bool,
}

#[derive(Deserialize)]
pub(crate) struct RemoveTasksReq {
    /// Removes the listed task ids in one store transaction. An empty list is a no-op.
    pub(crate) ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct LabelReq {
    pub(crate) label: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SaveAgentTemplateReq {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) description: String,
    /// Existing configured agent to capture. Kept for the editor's "Save as template" action.
    #[serde(default)]
    pub(crate) source: String,
    /// Existing template to duplicate under `name`.
    #[serde(default)]
    pub(crate) duplicate: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct TemplateVersionQuery {
    pub(crate) version: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CreateAgentTemplateReq {
    pub(crate) name: String,
    pub(crate) project: String,
    /// A complete form snapshot. The daemon copies only the documented portable fields.
    #[serde(default)]
    pub(crate) overrides: Option<serde_json::Value>,
    /// If present, control whether the resulting session starts.
    /// Otherwise, keep the template or override autostart value for the client's editor.
    #[serde(default)]
    pub(crate) start: Option<bool>,
}

/// An errand defined in the request body instead of a saved library entry.
/// It creates the same temporary agent as `/api/library/NAME/run`.
/// `text` is optional because commands such as `less` can run without additional input.
#[derive(Deserialize)]
pub(crate) struct RunReq {
    #[serde(default)]
    pub(crate) worktree: String,
    pub(crate) cols: Option<u16>,
    pub(crate) rows: Option<u16>,
    #[serde(default)]
    pub(crate) project: String,
    #[serde(default)]
    pub(crate) kind: crate::config::LibraryItemKind,
    /// A preset name or command line, interpreted as in a library entry.
    #[serde(default)]
    pub(crate) command: String,
    /// Selected Files-sidebar path, checked against the project and worktree scope. The client
    /// has already prepared and quoted `command`; the daemon does not substitute paths into it.
    #[serde(default)]
    pub(crate) path: String,
    /// Keep a file-action terminal open after its command exits so short output remains visible.
    #[serde(default)]
    pub(crate) hold: bool,
    #[serde(default)]
    pub(crate) text: String,
    /// The session label. `slug` converts it to the tmux session name.
    /// If empty with `host` set, the daemon generates a name. See `sandbox::host_session_name`.
    #[serde(default)]
    pub(crate) label: String,
    #[serde(default)]
    pub(crate) temp: bool,
    /// Explicit unsandboxed errand execution.
    #[serde(default)]
    pub(crate) host: bool,
    #[serde(default)]
    pub(crate) agent_template: String,
    /// Clone agent-owned process settings (presets, persistent /tmp, network, DNS, and limits)
    /// from this session. The selected project supplies mounts.
    #[serde(default)]
    pub(crate) like: String,
}

impl From<RunReq> for crate::application::launch::ExplicitLaunch {
    fn from(q: RunReq) -> Self {
        Self {
            worktree: q.worktree,
            cols: q.cols,
            rows: q.rows,
            project: q.project,
            kind: q.kind,
            command: q.command,
            path: q.path,
            hold: q.hold,
            text: q.text,
            label: q.label,
            temp: q.temp,
            host: q.host,
            agent_template: q.agent_template,
            like: q.like,
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct FileActionReq {
    #[serde(default)]
    pub(crate) worktree: String,
    #[serde(default)]
    pub(crate) project: String,
    pub(crate) path: String,
    pub(crate) command: String,
    #[serde(default)]
    pub(crate) host: bool,
}

#[derive(Deserialize)]
pub(crate) struct OpenAppsQuery {
    pub(crate) path: String,
}

#[derive(Deserialize)]
pub(crate) struct ConfigReq {
    pub(crate) text: String,
}

#[derive(Deserialize)]
pub(crate) struct ProjectPreviewReq {
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) temp: bool,
}

/// Accept numeric and textual Boolean flags for manual shell requests.
/// For example, `?files=1` and `?files=true` have the same meaning.
/// Reject unknown values with 400 to prevent typing errors from enabling a flag.
fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    use serde::de::Error;
    let s = String::deserialize(d)?;
    match s.trim() {
        "" | "0" | "false" | "no" | "off" => Ok(false),
        "1" | "true" | "yes" | "on" => Ok(true),
        other => Err(D::Error::custom(format!(
            "expected a yes or a no, got {other:?}"
        ))),
    }
}

fn optional_flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    flag(d).map(Some)
}

#[derive(Deserialize)]
pub(crate) struct BrowseReq {
    /// Case-sensitive name substring, applied before the response limit.
    #[serde(default)]
    pub(crate) filter: String,
    #[serde(default)]
    pub(crate) path: String,
    /// Include files only when requested.
    /// Directory selectors do not need file entries or their transfer costs.
    #[serde(default, deserialize_with = "flag")]
    pub(crate) files: bool,
    #[serde(default, deserialize_with = "flag")]
    pub(crate) hidden: bool,
    #[serde(default, deserialize_with = "flag")]
    pub(crate) gitignore: bool,
    #[serde(default)]
    pub(crate) limit: Option<usize>,
}

#[derive(Deserialize)]
pub(crate) struct ReadReq {
    pub(crate) path: String,
    #[serde(default)]
    pub(crate) root: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct FileReq {
    pub(crate) path: String,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) kind: String,
}

#[derive(Deserialize)]
pub(crate) struct FindFilesReq {
    #[serde(default)]
    pub(crate) path: String,
    #[serde(default)]
    pub(crate) q: String,
    #[serde(default, deserialize_with = "flag")]
    pub(crate) hidden: bool,
    #[serde(default)]
    pub(crate) limit: Option<usize>,
}

#[derive(Deserialize)]
pub(crate) struct SearchReq {
    #[serde(default)]
    pub(crate) path: String,
    #[serde(default)]
    pub(crate) q: String,
    #[serde(default)]
    pub(crate) include: String,
    #[serde(default)]
    pub(crate) exclude: String,
    #[serde(default, deserialize_with = "flag")]
    pub(crate) regex: bool,
    #[serde(default, deserialize_with = "flag")]
    pub(crate) case: bool,
    #[serde(default, deserialize_with = "flag")]
    pub(crate) word: bool,
    #[serde(default, deserialize_with = "flag")]
    pub(crate) hidden: bool,
    #[serde(default, deserialize_with = "flag")]
    pub(crate) gitignore: bool,
    #[serde(default)]
    pub(crate) limit: Option<usize>,
}

#[derive(Deserialize)]
pub(crate) struct GitReq {
    #[serde(default)]
    pub(crate) path: String,
    /// Absent means counts are wanted.
    #[serde(default, deserialize_with = "optional_flag")]
    pub(crate) counts: Option<bool>,
    /// The last status reply's stamp; a status-only read that still matches it is not resent.
    #[serde(default)]
    pub(crate) stamp: Option<String>,
}

pub(crate) enum ClientMsg {
    Redraw {
        cols: Option<u16>,
        rows: Option<u16>,
    },
    Sub {
        name: String,
        /// The client reconstructs live row deltas for this pane.
        row_delta: bool,
    },
    Unsub {
        name: String,
    },
    Keys(KeysReq),
    Resize(ResizeReq),
    Scroll(ScrollReq),
    Mouse(MouseReq),
    Paste(PasteReq),
    PastePrompt(PastePromptReq),
    Audio(AudioReq),
    /// The client window gained or lost focus, or its ability to show system
    /// notifications changed; picks the system notification owner.
    Focus {
        focused: bool,
        can_notify: bool,
    },
    /// Clear pending notifications by id, and all of one session when named.
    Dismiss {
        ids: Vec<u64>,
        session: Option<String>,
    },
    /// Messages the client has handled on this socket; paces live frames (`ws/flow.rs`).
    Ack {
        messages: u64,
    },
    /// The focused client's default terminal colors.
    TerminalColors(crate::tmux::TerminalColors),
    /// Host paths to report changes of, replacing the socket's last request.
    Watch {
        directories: Vec<String>,
        files: Vec<String>,
        checkouts: Vec<String>,
    },
}

pub(crate) use crate::music::AudioReq;

#[derive(Deserialize)]
pub(crate) struct PasteReq {
    #[serde(default)]
    pub(crate) image_data: Option<Vec<u8>>,
    #[serde(default)]
    pub(crate) run_id: Option<u64>,
    #[serde(default)]
    pub(crate) trace_id: String,
    pub(crate) name: String,
    pub(crate) text: String,
}

#[derive(Deserialize)]
pub(crate) struct PastePromptReq {
    pub(crate) name: String,
    pub(crate) prompt: String,
}

#[derive(Deserialize)]
pub(crate) struct MouseReq {
    #[serde(default)]
    pub(crate) trace_id: String,
    pub(crate) name: String,
    /// press | release | drag | wheelup | wheeldown
    pub(crate) action: String,
    /// 0/1/2 = left/middle/right. Ignored for the wheel.
    #[serde(default)]
    pub(crate) button: u8,
    pub(crate) col: u16,
    pub(crate) row: u16,
    /// How many times to repeat the report. The client batches wheel events so a single
    /// gesture notch does not spawn one tmux process per scrolled line.
    #[serde(default)]
    pub(crate) count: u8,
}

#[derive(Deserialize)]
pub(crate) struct ScrollReq {
    pub(crate) name: String,
    /// Lines scrolled up into scrollback. 0 returns to the live bottom.
    pub(crate) off: u32,
    /// Echoed back in the response so the client can reject a stale reply to an older request.
    #[serde(default)]
    pub(crate) request_id: u64,
}

#[derive(Deserialize)]
pub(crate) struct KeysReq {
    #[serde(default)]
    pub(crate) run_id: Option<u64>,
    #[serde(default)]
    pub(crate) trace_id: String,
    pub(crate) name: String,
    /// tmux key names (Enter, C-c, Up) unless `literal`, in which case raw text.
    pub(crate) keys: Vec<String>,
    #[serde(default)]
    pub(crate) literal: bool,
}

#[derive(Deserialize)]
pub(crate) struct ResizeReq {
    pub(crate) name: String,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
}

#[cfg(test)]
#[path = "types_tests.rs"]
mod tests;
