//! The values a call's arguments name (`values::Reference`): cards, agents, worktrees,
//! tasks, workers and runs, given as `{"$ref": KIND, ...}` objects or, where the API takes
//! them, as plain strings (a card key, an agent name, `"host"`). Lists and single values
//! decode alike. References name things; the namespaces resolve them against live state.
use anyhow::{Result, bail};
use serde_json::Value as Json;

/// Each element of a value that may be one item or a list of them.
fn items(value: &Json) -> Vec<&Json> {
    match value {
        Json::Null => Vec::new(),
        Json::Array(items) => items.iter().collect(),
        other => vec![other],
    }
}

fn kind(value: &Json) -> Option<&str> {
    value.get("$ref").and_then(Json::as_str)
}

fn field<'a>(value: &'a Json, name: &str) -> &'a str {
    value.get(name).and_then(Json::as_str).unwrap_or_default()
}

/// Card references: the stable ID when a `Card` value was given, else the key.
pub(super) fn cards(value: &Json) -> Result<Vec<String>> {
    items(value)
        .into_iter()
        .map(|item| match (item.as_str(), kind(item)) {
            (Some(key), _) if !key.trim().is_empty() => Ok(key.trim().to_owned()),
            (None, Some("card")) if !field(item, "id").is_empty() => {
                Ok(field(item, "id").to_owned())
            }
            (None, Some("card")) if !field(item, "key").is_empty() => {
                Ok(field(item, "key").to_owned())
            }
            _ => bail!("expected a card or a card key, got {item}"),
        })
        .collect()
}

/// Who a task, an assignment or a prompt goes to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum AgentRef {
    Host,
    /// An agent by stable identity (when known) and name.
    Agent {
        id: Option<String>,
        name: String,
    },
}

impl AgentRef {
    pub(super) fn parse(value: &Json) -> Result<Self> {
        if let Some(name) = value.as_str() {
            let name = name.trim();
            if name.is_empty() {
                bail!("an agent name is required");
            }
            return Ok(if name == crate::tasks::HOST {
                Self::Host
            } else {
                Self::Agent {
                    id: None,
                    name: name.to_owned(),
                }
            });
        }
        // `Agent` values as references, and the override `run reassign` stores (a value
        // or a reference: either has `id` and `name`).
        let (id, name) = (field(value, "id"), field(value, "name"));
        if value.is_object() && (!id.is_empty() || !name.is_empty()) {
            return Ok(Self::Agent {
                id: Some(id.to_owned()).filter(|id| !id.is_empty()),
                name: name.to_owned(),
            });
        }
        bail!("expected an agent, an agent name or \"host\", got {value}")
    }

    /// Whether the script named the agent by value (an `Agent` input or result) rather than
    /// by a name string.
    pub(super) fn by_value(value: &Json) -> bool {
        kind(value) == Some("agent")
    }
}

/// What a decision, notice, task or card is attached to (`about=`, `link=`, `target=`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Subject {
    Worktree(String),
    /// A card by ID or key.
    Card(String),
    Task(String),
    Run(String),
}

impl Subject {
    pub(super) fn list(value: &Json) -> Result<Vec<Self>> {
        items(value)
            .into_iter()
            .map(|item| {
                let id = field(item, "id").to_owned();
                Ok(match kind(item) {
                    Some("worktree") if !id.is_empty() => Self::Worktree(id),
                    Some("card") => Self::Card(cards(item)?.remove(0)),
                    Some("task") if !id.is_empty() => Self::Task(id),
                    Some("run") if !id.is_empty() => Self::Run(id),
                    _ => bail!("expected a worktree, card, task or run, got {item}"),
                })
            })
            .collect()
    }

    /// The board link kind and target this subject is stored as.
    pub(super) fn link(&self) -> (&'static str, &str) {
        match self {
            Self::Worktree(id) => ("worktree", id),
            Self::Card(card) => ("card", card),
            Self::Task(id) => ("task", id),
            Self::Run(id) => ("run", id),
        }
    }
}

/// An operand of `wait_any` / `wait_all`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Waitable {
    Task(String),
    /// A worker waits as its task does.
    Worker(String),
    Run(String),
}

impl Waitable {
    pub(super) fn list(value: &Json) -> Result<Vec<Self>> {
        items(value)
            .into_iter()
            .map(|item| {
                Ok(match kind(item) {
                    Some("task") if !field(item, "id").is_empty() => {
                        Self::Task(field(item, "id").to_owned())
                    }
                    Some("worker") if !field(item, "task").is_empty() => {
                        Self::Worker(field(item, "task").to_owned())
                    }
                    Some("run") if !field(item, "id").is_empty() => {
                        Self::Run(field(item, "id").to_owned())
                    }
                    _ => bail!("expected a task, worker or run, got {item}"),
                })
            })
            .collect()
    }
}
