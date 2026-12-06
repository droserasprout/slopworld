//! Pure occurrence eligibility, claim identity, and deadline advancement. The
//! coordinator owns persistence and applies these plans under the runtime gate.
use super::{records::Occurrence, runtime::Activation};
use crate::config::{TimerCfg, timer_trigger::Trigger};

pub(super) struct Plan {
    // None means a durable claim already exists: advance without executing again.
    pub(super) claim: Option<Occurrence>,
    pub(super) next_deadline: Option<u64>,
    pub(super) action: TimerCfg,
}

/// A calendar occurrence stays eligible this long after its minute when scheduler
/// checks are delayed (a long session operation, a brief suspend). Longer gaps count
/// as downtime and are not replayed.
pub(super) const CALENDAR_GRACE_SECS: u64 = 300;

pub(super) fn scheduled(
    active: &Activation,
    record: Option<&Occurrence>,
    previous_check: Option<u64>,
    now: u64,
    elapsed: u64,
) -> Option<Plan> {
    let calendar = matches!(active.trigger, Trigger::Calendar(_));
    let (due, scheduled_at) = if let Some(deadline) = active.next {
        (elapsed >= deadline, deadline)
    } else if let Some(checked) = previous_check.filter(|_| calendar) {
        // At most one occurrence after the previous check, the activation, and the
        // last claim; no downtime backlog. A check never sees a minute twice.
        let after = checked
            .max(now.saturating_sub(CALENDAR_GRACE_SECS))
            .max(active.calendar_after)
            .max(record.map_or(0, |r| r.calendar_at));
        match active.trigger.next_calendar(after).filter(|at| *at <= now) {
            Some(at) => (true, at),
            None => (false, 0),
        }
    } else {
        (false, 0)
    };
    if !due {
        return None;
    }
    let key = format!("{}:{scheduled_at}", active.id);
    let claim = record.is_none_or(|r| r.key != key).then(|| {
        claimed(
            now,
            key,
            if calendar {
                scheduled_at
            } else {
                record.map_or(0, |r| r.calendar_at)
            },
        )
    });
    let next_deadline = match (&active.trigger, active.next) {
        (Trigger::Interval(period), Some(deadline)) => deadline
            .checked_add((elapsed.saturating_sub(deadline) / period + 1).saturating_mul(*period)),
        _ => None,
    };
    Some(Plan {
        claim,
        next_deadline,
        action: active.config.clone(),
    })
}

// Manual claims preserve scheduled identity and the calendar watermark, leaving
// activation and deadlines entirely outside the manual path.
pub(super) fn manual(record: Option<&Occurrence>, now: u64) -> Occurrence {
    claimed(
        now,
        record.map_or_else(String::new, |r| r.key.clone()),
        record.map_or(0, |r| r.calendar_at),
    )
}

fn claimed(now: u64, key: String, calendar_at: u64) -> Occurrence {
    Occurrence {
        at: now,
        calendar_at,
        key,
        outcome: "Claimed; submission may be uncertain after interruption".into(),
    }
}

#[cfg(test)]
#[path = "planning_tests.rs"]
mod tests;
