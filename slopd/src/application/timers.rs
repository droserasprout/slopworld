//! Timer claim and execution coordination. Planning owns occurrence decisions;
//! runtime owns activation anchors; session delivery owns readiness and guarded input.
use super::{Application, Configuration};
use crate::config::{Config, LibraryItemKind, TimerCfg, timer_trigger::Trigger};
use crate::session::SessionRuntime;
use anyhow::{Result, ensure};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex;

mod actions;
mod planning;
mod records;
mod runtime;
mod status;
use records::{History, Occurrence, Records};
use runtime::Runtime;

pub(crate) struct Timers {
    records: Records,
    started: Instant,
    // Protects activation and deadline updates. Release before file I/O and action
    // execution: worker/launch commits can reconcile timers. The session operation
    // boundary serializes claim -> execution -> outcome and is acquired before this gate.
    runtime: Mutex<Runtime>,
}
impl Timers {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            records: Records { path },
            started: Instant::now(),
            runtime: Mutex::new(Runtime::default()),
        }
    }

    /// Called inside the configuration operation after accepting a catalog. This
    /// observes even a disable/enable pair between maintenance passes.
    pub(crate) async fn reconcile(&self, cfg: &Config) {
        self.runtime.lock().await.reconcile(
            cfg,
            crate::clock::unix_ms() / 1000,
            self.started.elapsed().as_secs(),
        );
    }

    pub(crate) fn preview(&self, timer: &TimerCfg) -> Result<Vec<u64>> {
        Ok(Trigger::parse(timer)?.preview(
            crate::clock::unix_ms() / 1000,
            self.started.elapsed().as_secs(),
        ))
    }

    pub(crate) async fn tick(
        &self,
        sessions: &Arc<SessionRuntime>,
        app: &Application,
    ) -> Result<bool> {
        self.tick_with(sessions, app, || {
            (
                crate::clock::unix_ms() / 1000,
                self.started.elapsed().as_secs(),
            )
        })
        .await
    }

    #[cfg(test)]
    async fn tick_at(
        &self,
        sessions: &Arc<SessionRuntime>,
        app: &Application,
        now: u64,
        elapsed: u64,
    ) -> Result<bool> {
        self.tick_with(sessions, app, || (now, elapsed)).await
    }

    async fn tick_with(
        &self,
        sessions: &Arc<SessionRuntime>,
        app: &Application,
        clock: impl Fn() -> (u64, u64),
    ) -> Result<bool> {
        // Maintenance ticks every second. Decide without the daemon-wide exclusive
        // boundary whether any occurrence can be due; only then serialize claim ->
        // execution -> outcome under it. Ignoring records over-approximates due-ness:
        // a record only raises the calendar watermark or suppresses a repeat claim.
        // The admitted pass reconciles and samples the clock again.
        let reconciled = {
            let (now, elapsed) = clock();
            let cfg = Configuration::new(app).config().await;
            let mut runtime = self.runtime.lock().await;
            let changed = runtime.reconcile(&cfg, now, elapsed);
            let previous = runtime.checked;
            if previous == Some((now, elapsed)) && !changed {
                return Ok(false);
            }
            let maybe_due = runtime.activations.values().any(|active| {
                planning::scheduled(
                    active,
                    None,
                    previous.map(|(checked, _)| checked),
                    now,
                    elapsed,
                )
                .is_some()
            });
            // Activation changes still take the admitted path, which prunes the
            // records of removed timers before a same-named timer can be planned.
            if !maybe_due && !changed {
                runtime.checked = Some((now, elapsed));
                return Ok(false);
            }
            changed
        };
        sessions
            .session_operation(sessions.admitted_request(async {
                // Sample the clocks once admitted: a pass that waited behind a long
                // session operation must not evaluate the minute it started in.
                let (now, elapsed) = clock();
                let cfg = Configuration::new(app).config().await;
                // Reconcile again: configuration may have changed while unlocked.
                let (changed, previous) = {
                    let mut runtime = self.runtime.lock().await;
                    (
                        runtime.reconcile(&cfg, now, elapsed) || reconciled,
                        runtime.checked,
                    )
                };
                if previous == Some((now, elapsed)) && !changed {
                    return Ok(false);
                }
                let mut records = self.scheduling_history(&cfg).await?;
                let mut targeted = HashSet::new();
                let mut published = changed;
                let names: Vec<_> = self
                    .runtime
                    .lock()
                    .await
                    .activations
                    .keys()
                    .cloned()
                    .collect();
                for name in &names {
                    // Plan under the gate, then persist the claim without holding it.
                    let (id, mut plan) = {
                        let runtime = self.runtime.lock().await;
                        let Some(active) = runtime.activations.get(name) else {
                            continue;
                        };
                        let Some(plan) = planning::scheduled(
                            active,
                            records.get(name),
                            previous.map(|(checked, _)| checked),
                            now,
                            elapsed,
                        ) else {
                            continue;
                        };
                        (active.id.clone(), plan)
                    };
                    let claim = plan.claim.take();
                    let execute = claim.is_some();
                    if let Some(claim) = claim {
                        self.claim(&mut records, name, claim).await?;
                    }
                    // A failed claim leaves the deadline intact for retry. Once claimed, even
                    // a busy target consumes this occurrence. Intervals retain their anchor.
                    // A re-armed activation keeps its own deadline.
                    if let Some(active) = self
                        .runtime
                        .lock()
                        .await
                        .activations
                        .get_mut(name)
                        .filter(|active| active.id == id)
                    {
                        active.next = plan.next_deadline;
                    }
                    if execute {
                        let outcome = Self::execute(&cfg, app, &mut targeted, &plan.action).await;
                        self.persist_outcome(&mut records, name, outcome).await;
                    }
                    published = true;
                }
                self.runtime.lock().await.checked = Some((now, elapsed));
                Ok(published)
            }))
            .await
    }

    // Claim history for a scheduling pass. Claims of timers no longer in the catalog
    // are pruned so a later timer with the same name starts without their watermark
    // or outcome.
    async fn scheduling_history(&self, cfg: &Config) -> Result<BTreeMap<String, Occurrence>> {
        let mut records = self.history().await?;
        let before = records.len();
        records.retain(|name, _| {
            cfg.library
                .iter()
                .any(|item| item.kind == LibraryItemKind::Timer && item.name == *name)
        });
        if records.len() != before
            && let Err(error) = self.records.save(&records).await
        {
            tracing::warn!(%error, "pruning removed timer records failed");
        }
        Ok(records)
    }

    // Manual activation does not enable a timer, consume its one-shot deadline, or
    // move its interval anchor. It uses the same admission and durable claim path.
    pub(crate) async fn run_now(
        &self,
        sessions: &Arc<SessionRuntime>,
        app: &Application,
        name: &str,
    ) -> Result<()> {
        sessions
            .session_operation(sessions.admitted_request(async {
                let cfg = Configuration::new(app).config().await;
                let item = cfg
                    .library_item(name)
                    .ok_or_else(|| anyhow::anyhow!("Timer not found: {name}"))?;
                ensure!(item.kind == LibraryItemKind::Timer, "Choose a Timer.");
                let timer = item
                    .timer
                    .ok_or_else(|| anyhow::anyhow!("Timer settings are missing."))?;
                Trigger::parse(&timer)?;
                let mut records = self.history().await?;
                let claim = planning::manual(records.get(name), crate::clock::unix_ms() / 1000);
                self.claim(&mut records, name, claim).await?;
                let outcome = Self::execute(&cfg, app, &mut HashSet::new(), &timer).await;
                self.persist_outcome(&mut records, name, outcome).await;
                Ok(())
            }))
            .await
    }

    // Unreadable history is moved aside rather than stopping every timer.
    async fn history(&self) -> Result<BTreeMap<String, Occurrence>> {
        Ok(match self.records.load_or_quarantine().await? {
            History::Read(records) => records,
            History::Quarantined(note) => {
                self.runtime.lock().await.history_note = Some(note);
                BTreeMap::new()
            }
        })
    }

    async fn claim(
        &self,
        records: &mut BTreeMap<String, Occurrence>,
        name: &str,
        claim: Occurrence,
    ) -> Result<()> {
        records.insert(name.into(), claim);
        self.records.save(records).await?;
        // A readable history exists again, so the quarantine note no longer applies.
        self.runtime.lock().await.history_note = None;
        Ok(())
    }

    async fn execute(
        cfg: &Config,
        app: &Application,
        targeted: &mut HashSet<String>,
        timer: &TimerCfg,
    ) -> String {
        actions::execute(cfg, app, targeted, timer)
            .await
            .unwrap_or_else(|error| format!("Withheld: {error:#}"))
    }

    async fn persist_outcome(
        &self,
        records: &mut BTreeMap<String, Occurrence>,
        name: &str,
        outcome: String,
    ) {
        tracing::info!(timer = %name, %outcome, "timer occurrence");
        if let Some(record) = records.get_mut(name) {
            record.outcome = outcome;
        }
        // A failed outcome write must not retry input: the durable claim already won.
        if let Err(error) = self.records.save(records).await {
            tracing::warn!(timer = %name, %error, "timer outcome write failed; retaining claim");
        }
    }
}

#[cfg(test)]
#[path = "timers_tests.rs"]
mod tests;
