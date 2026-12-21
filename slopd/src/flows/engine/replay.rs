//! Journal replay: the [`CallHandler`] the engine evaluates a run with.
//!
//! Each call the script makes takes the next journal entry. A recorded entry must match the
//! call's name and arguments (else the run diverged from its journal, a bug in determinism or a
//! tampered journal), then answers its outcome. Past the end the call is new: `Pending`, and the
//! step function returns it as `Step::Next`.

use std::cell::Cell;

use super::runs::JournalEntry;
use crate::flows::api::call::{Answer, Call, CallHandler};
use crate::flows::store::{JournalState, Outcome};

/// The error a skipped call raises in the script.
pub(crate) const SKIPPED: &str = "skipped by the user";

/// Longest argument text quoted in a divergence message.
const QUOTE_CHARS: usize = 300;

pub(crate) struct Replay<'j> {
    journal: &'j [JournalEntry],
    position: Cell<usize>,
}

impl<'j> Replay<'j> {
    pub(crate) fn new(journal: &'j [JournalEntry]) -> Self {
        Self {
            journal,
            position: Cell::new(0),
        }
    }

    /// Entries consumed so far. After a `Step::Next`, the journal position of the next call:
    /// equal to the journal length for a new call, or the index of a `started` entry the engine
    /// must resolve as uncertain instead of executing again.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the engine reads positions from the journal rows")
    )]
    pub(crate) fn position(&self) -> usize {
        self.position.get()
    }
}

impl CallHandler for Replay<'_> {
    fn answer(&self, call: &Call) -> Answer {
        let position = self.position.get();
        let Some(entry) = self.journal.get(position) else {
            return Answer::Pending;
        };
        if entry.call != *call {
            return Answer::Diverged(format!(
                "the flow diverged from its journal at call {position}: the run recorded {}, the flow now makes {}",
                quote(&entry.call),
                quote(call)
            ));
        }
        match (entry.state, &entry.outcome) {
            (JournalState::Finished, Some(Outcome::Value(value))) => {
                self.position.set(position.saturating_add(1));
                Answer::Value(value.clone())
            }
            (JournalState::Finished, Some(Outcome::Error(message))) => {
                self.position.set(position.saturating_add(1));
                Answer::Error(message.clone())
            }
            (JournalState::Skipped, _) => {
                self.position.set(position.saturating_add(1));
                Answer::Error(SKIPPED.to_owned())
            }
            // Started without an outcome: the call may or may not have happened. Suspend at it
            // without consuming it; `position` tells the engine it is not a new call.
            (JournalState::Started, _) => Answer::Pending,
            (JournalState::Finished, None) => Answer::Diverged(format!(
                "journal entry {position} ({}) is finished without an outcome",
                entry.call.name
            )),
        }
    }
}

fn quote(call: &Call) -> String {
    let args = call.args.to_string();
    let mut quoted: String = args.chars().take(QUOTE_CHARS).collect();
    if quoted.len() < args.len() {
        quoted.push('…');
    }
    format!("{}({quoted})", call.name)
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
