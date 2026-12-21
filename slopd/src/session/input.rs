//! Ordered terminal input batching.

use super::*;

// Let the terminal application process typed input before the next Enter.
pub(super) const ENTER_GAP: Duration = Duration::from_millis(150);

pub(crate) enum Input {
    Keys {
        keys: Vec<String>,
        literal: bool,
    },
    Bytes(Vec<u8>),
    // Keep the paste intact. tmux adds paste markers only when the receiving application requests them.
    Paste {
        bytes: Vec<u8>,
    },
    // Follow-up input rechecks the live foreground command at consumption, including after the gap.
    AgentPaste {
        bytes: Vec<u8>,
    },
    // The consumer also rechecks the screen for a selection dialog that opened since
    // admission (during the paste/Enter gap): Enter would confirm its highlighted option.
    AgentEnter {
        ui: crate::session::dialogs::AgentUi,
    },
    // Executed by the single consumer, preserving the pause relative to queued input.
    Gap(Duration),
    // Completes only after all previous input has passed the run-identity check.
    Fence(tokio::sync::oneshot::Sender<()>),
}

/// A flat command and the traces that belong to the terminal send it represents.
pub(crate) struct QueuedInput {
    pub(crate) command: Input,
    pub(crate) traces: Vec<Arc<crate::latency::InputTrace>>,
    /// Needs-input entries this input answers once delivered: those pending for the
    /// session when the user typed it, including one restored from before a restart that
    /// no prompt of this run numbers. A prompt raised after that has its own entry.
    pub(crate) answers: Vec<u64>,
    /// The input prompt this input answers once delivered, with every earlier one: the
    /// session's unanswered prompt when the user typed it (`LivePrompts`), whose entry
    /// may not be raised yet. A prompt rung after that waits for its own answer.
    pub(crate) prompt: Option<u64>,
}

impl QueuedInput {
    pub(crate) fn new(command: Input) -> Self {
        Self {
            command,
            traces: Vec::new(),
            answers: Vec::new(),
            prompt: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn traced(command: Input, trace: Arc<crate::latency::InputTrace>) -> Self {
        Self {
            command,
            traces: vec![trace],
            answers: Vec::new(),
            prompt: None,
        }
    }
}

impl Input {
    /// Whether delivering it puts something in front of the agent: an empty key list or
    /// paste answers nothing.
    pub(crate) fn types_something(&self) -> bool {
        match self {
            Input::Keys { keys, .. } => keys.iter().any(|key| !key.is_empty()),
            Input::Bytes(bytes) | Input::Paste { bytes } => !bytes.is_empty(),
            Input::AgentPaste { .. }
            | Input::AgentEnter { .. }
            | Input::Gap(_)
            | Input::Fence(_) => false,
        }
    }
}

impl From<Input> for QueuedInput {
    fn from(command: Input) -> Self {
        Self::new(command)
    }
}

// Leave headroom: tmux 3.7c send-keys -H delivered 996 bytes but rejected 997.
pub(super) const INPUT_BATCH: usize = 800;
const INPUT_KEYS: usize = 100;

pub(super) fn merge_input(items: Vec<QueuedInput>) -> Vec<QueuedInput> {
    let mut out: Vec<QueuedInput> = Vec::new();
    for mut item in items {
        let merged = if let Some(previous) = out.last_mut() {
            let merged = match (&mut previous.command, &item.command) {
                (Input::Bytes(acc), Input::Bytes(b)) if acc.len() + b.len() <= INPUT_BATCH => {
                    acc.extend_from_slice(b);
                    true
                }
                (
                    Input::Keys {
                        keys: acc,
                        literal: had,
                    },
                    Input::Keys { keys, literal },
                ) if *had == *literal && acc.len() + keys.len() <= INPUT_KEYS => {
                    acc.extend(keys.iter().cloned());
                    true
                }
                _ => false,
            };
            if merged {
                previous.traces.append(&mut item.traces);
                previous.answers.append(&mut item.answers);
                previous.prompt = previous.prompt.max(item.prompt);
            }
            merged
        } else {
            false
        };
        if !merged {
            out.push(item);
        }
    }
    out
}
