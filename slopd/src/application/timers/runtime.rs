//! Per-daemon activation identity and monotonic deadlines. Trigger parsing belongs to config.
use crate::config::{Config, LibraryItemKind, TimerCfg, timer_trigger::Trigger};
use std::collections::{BTreeMap, HashSet};

pub(super) struct Activation {
    pub(super) id: String,
    pub(super) config: TimerCfg,
    pub(super) trigger: Trigger,
    pub(super) next: Option<u64>,
    pub(super) calendar_after: u64,
}
#[derive(Default)]
pub(super) struct Runtime {
    pub(super) activations: BTreeMap<String, Activation>,
    pub(super) checked: Option<(u64, u64)>,
    // Set when unreadable claim history was moved aside; status shows it for
    // timers with no newer attempt.
    pub(super) history_note: Option<String>,
}

/// Activation identity: the fields that decide when a timer runs.
pub(super) fn same_schedule(a: &TimerCfg, b: &TimerCfg) -> bool {
    a.enabled == b.enabled
        && a.trigger == b.trigger
        && a.schedule == b.schedule
        && a.timezone == b.timezone
}

impl Runtime {
    pub(super) fn reconcile(&mut self, cfg: &Config, now: u64, elapsed: u64) -> bool {
        let mut retained = HashSet::new();
        let mut changed = false;
        for item in cfg
            .library
            .iter()
            .filter(|i| i.kind == LibraryItemKind::Timer)
        {
            let Some(timer) = item.timer.clone().filter(|t| t.enabled) else {
                continue;
            };
            retained.insert(item.name.clone());
            // Only schedule edits re-arm. Payload edits (prompt, target, project or
            // Library renames) keep the anchor, so a one-shot cannot fire again.
            if let Some(active) = self
                .activations
                .get_mut(&item.name)
                .filter(|a| same_schedule(&a.config, &timer))
            {
                active.config = timer;
                continue;
            }
            match Trigger::parse(&timer) {
                Ok(trigger) => {
                    let next = trigger.relative_deadline(elapsed);
                    self.activations.insert(
                        item.name.clone(),
                        Activation {
                            id: uuid::Uuid::new_v4().to_string(),
                            config: timer,
                            trigger,
                            next,
                            calendar_after: now,
                        },
                    );
                    changed = true;
                }
                Err(error) => {
                    self.activations.remove(&item.name);
                    tracing::warn!(timer = %item.name, %error, "invalid timer trigger; skipping");
                }
            }
        }
        self.activations.retain(|name, _| {
            let keep = retained.contains(name);
            changed |= !keep;
            keep
        });
        changed
    }
}
