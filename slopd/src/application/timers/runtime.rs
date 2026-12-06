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
    // Shown for timers with no attempt since the history was quarantined.
    pub(super) history_note: Option<String>,
}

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
        // Library items have no other identity: infer a rename only from one gone activation
        // plus one new enabled timer with the same schedule.
        let gone: Vec<&String> = self
            .activations
            .keys()
            .filter(|name| {
                !cfg.library
                    .iter()
                    .any(|i| &i.name == *name && i.kind == LibraryItemKind::Timer)
            })
            .collect();
        let added: Vec<&str> = cfg
            .library
            .iter()
            .filter(|i| {
                i.kind == LibraryItemKind::Timer
                    && i.timer
                        .as_ref()
                        .is_some_and(|t| t.enabled && Trigger::parse(t).is_ok())
                    && !self.activations.contains_key(&i.name)
            })
            .map(|i| i.name.as_str())
            .collect();
        let mut rename = match (gone.as_slice(), added.as_slice()) {
            ([old], [new]) => Some(((*old).clone(), (*new).to_owned())),
            _ => None,
        };
        for item in cfg
            .library
            .iter()
            .filter(|i| i.kind == LibraryItemKind::Timer)
        {
            let Some(timer) = item.timer.clone().filter(|t| t.enabled) else {
                continue;
            };
            retained.insert(item.name.clone());
            // A renamed timer keeps its anchor and phase.
            if rename.as_ref().is_some_and(|(old, new)| {
                *new == item.name
                    && self
                        .activations
                        .get(old)
                        .is_some_and(|a| same_schedule(&a.config, &timer))
            }) && let Some((old, _)) = rename.take()
                && let Some(active) = self.activations.remove(&old)
            {
                self.activations.insert(item.name.clone(), active);
                changed = true;
            }
            // Only schedule edits re-arm, so a one-shot cannot fire again after a payload edit.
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
