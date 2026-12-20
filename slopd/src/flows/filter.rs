//! Whether a workspace event matches an event trigger (`card.moved(to="review")`,
//! `task.finished(status="done")`, ...). Pure: no executor or engine state, so the engine's
//! trigger dispatch and the executor's `wait_event` share it.
//!
//! A trigger matches an event of its kind whose payload satisfies every filter the trigger
//! set. Columns match by role or name ([`ColumnRef::matches`]). A filter this module does not
//! know for the kind never matches, so a newer trigger cannot fire more widely than written.

use serde_json::Value as Json;

use super::api::decl::TriggerSpec;
use super::events::{ColumnRef, EventKind, WorkspaceEvent};

/// Whether `event` matches `trigger`. Start and schedule triggers match no event.
pub(crate) fn matches(trigger: &TriggerSpec, event: &WorkspaceEvent) -> bool {
    let TriggerSpec::Event { kind, filter } = trigger else {
        return false;
    };
    kind == event.kind.name()
        && filter
            .iter()
            .all(|(key, wanted)| satisfies(&event.kind, key, wanted))
}

/// One filter against the payload.
fn satisfies(kind: &EventKind, key: &str, wanted: &Json) -> bool {
    match (kind, key) {
        (EventKind::CardCreated { column, .. }, "column") => column_is(column, wanted),
        (EventKind::CardMoved { to, .. }, "to") => column_is(to, wanted),
        (EventKind::CardMoved { from, .. }, "from") => column_is(from, wanted),
        (EventKind::CardAssigned { to, .. }, "to") => {
            text(wanted).is_some_and(|wanted| to.as_deref() == Some(wanted))
        }
        (EventKind::CardLabeled { added, .. }, "label") => text(wanted)
            .is_some_and(|wanted| added.iter().any(|label| label.eq_ignore_ascii_case(wanted))),
        (EventKind::TaskFinished { status, .. }, "status") => {
            text(wanted).is_some_and(|wanted| status == wanted)
        }
        (EventKind::TaskSent { to, .. }, "to") => text(wanted).is_some_and(|wanted| to == wanted),
        (EventKind::CheckFinished { passed, .. }, "passed") => wanted.as_bool() == Some(*passed),
        _ => false,
    }
}

fn column_is(column: &ColumnRef, wanted: &Json) -> bool {
    text(wanted).is_some_and(|wanted| column.matches(wanted))
}

fn text(value: &Json) -> Option<&str> {
    value.as_str()
}

#[cfg(test)]
#[path = "filter_tests.rs"]
mod tests;
