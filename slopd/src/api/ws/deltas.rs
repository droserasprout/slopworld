//! Per-socket live screen baselines and row-delta projection.
//! Subscriptions (commands) opt panes in; send_authorized (outbound) projects and
//! commits under the sink lock, so baselines advance in wire order.

use std::collections::HashMap;
use std::sync::Arc;

use crate::session::ScreenView;
use crate::shared::wire;

/// Live frames this socket delivered per opted-in pane, plus the one in flight.
#[derive(Default)]
pub(super) struct ScreenDeltas {
    panes: HashMap<String, Option<Baseline>>,
    /// Becomes the pane baseline only after the socket accepts the message.
    pending: Option<(String, Baseline)>,
}

/// The client's reconstructed rows after the last delivered live frame.
#[derive(Clone)]
struct Baseline {
    seq: u64,
    cols: u16,
    lines: Arc<[Arc<str>]>,
}

impl Baseline {
    fn of(screen: &ScreenView) -> Self {
        Self {
            seq: screen.seq,
            cols: screen.cols,
            lines: Arc::clone(&screen.lines),
        }
    }
}

impl ScreenDeltas {
    /// Start or restart a pane. Its next live frame is complete.
    pub(super) fn enable(&mut self, name: &str) {
        self.unstage(name);
        self.panes.insert(name.to_owned(), None);
    }

    pub(super) fn disable(&mut self, name: &str) {
        self.unstage(name);
        self.panes.remove(name);
    }

    #[cfg(test)]
    pub(super) fn pane_count(&self) -> usize {
        self.panes.len()
    }

    /// Subscriptions change outside the sink lock, so a send for this pane may still be
    /// in flight. Its commit must not restore the old baseline over the restart; the
    /// client keeps decoding against every frame it receives, so a complete frame next
    /// is always safe.
    fn unstage(&mut self, name: &str) {
        if self
            .pending
            .as_ref()
            .is_some_and(|(staged, _)| staged == name)
        {
            self.pending = None;
        }
    }

    /// Project one live frame for this socket and stage it as the pane baseline.
    /// `None` sends the shared complete encoding. History replies never touch baselines.
    pub(super) fn project(&mut self, screen: &ScreenView) -> Option<wire::ScreenView> {
        self.pending = None;
        if screen.off != 0 || screen.request_id != 0 {
            return None;
        }
        let previous = self.panes.get(&screen.name)?;
        let delta = previous
            .as_ref()
            .filter(|base| base.cols == screen.cols && base.lines.len() == screen.lines.len())
            .map(|base| (base.seq, plan(&base.lines, &screen.lines)));
        self.pending = Some((screen.name.clone(), Baseline::of(screen)));
        let (base_seq, plan) = delta?;
        let mut view = wire::ScreenView::from(&ScreenView {
            lines: Arc::from([]),
            ..screen.clone()
        });
        view.base_seq = Some(base_seq);
        view.shift = plan.shift;
        // Terminal rows are bounded far below u32::MAX.
        view.delta_rows = plan
            .rows
            .iter()
            .filter_map(|&(row, _)| u32::try_from(row).ok())
            .collect();
        view.lines = plan
            .rows
            .into_iter()
            .map(|(_, line)| line.to_string())
            .collect();
        Some(view)
    }

    /// The staged frame reached the sink. A pane unsubscribed or restarted meanwhile
    /// keeps that state.
    pub(super) fn commit(&mut self) {
        if let Some((name, baseline)) = self.pending.take()
            && let Some(slot) = self.panes.get_mut(&name)
        {
            *slot = Some(baseline);
        }
    }
}

/// Rows to resend, with their text, after an optional upward scroll of the retained rows.
#[derive(Debug, PartialEq, Eq)]
struct Plan {
    shift: u32,
    rows: Vec<(usize, Arc<str>)>,
}

fn same(a: &Arc<str>, b: &Arc<str>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

/// Whether `after[row]` differs once `before` moved up by `shift`; vacated rows are empty.
fn differs(before: &[Arc<str>], shift: usize, row: usize, line: &Arc<str>) -> bool {
    match before.get(row + shift) {
        Some(old) => !same(old, line),
        None => !line.is_empty(),
    }
}

/// Changed rows for one shift, counting no further than `limit`.
fn changed_after(before: &[Arc<str>], after: &[Arc<str>], shift: usize, limit: usize) -> usize {
    let mut changed = 0;
    for (row, line) in after.iter().enumerate() {
        if differs(before, shift, row, line) {
            changed += 1;
            if changed >= limit {
                break;
            }
        }
    }
    changed
}

/// Pick the shift that resends the fewest rows. Scrolling output moves an old row to
/// the top, so only shifts that align some old row with the new first row are tried.
fn plan(before: &[Arc<str>], after: &[Arc<str>]) -> Plan {
    let mut best_shift = 0;
    let mut best = changed_after(before, after, 0, usize::MAX);
    if best > 1
        && let Some(top) = after.first()
    {
        for (shift, old) in before.iter().enumerate().skip(1) {
            if !same(old, top) {
                continue;
            }
            let changed = changed_after(before, after, shift, best);
            if changed < best {
                best = changed;
                best_shift = shift;
            }
        }
    }
    let rows = after
        .iter()
        .enumerate()
        .filter(|&(row, line)| differs(before, best_shift, row, line))
        .map(|(row, line)| (row, Arc::clone(line)))
        .collect();
    Plan {
        shift: u32::try_from(best_shift).unwrap_or(0),
        rows,
    }
}

#[cfg(test)]
#[path = "deltas_tests.rs"]
mod tests;
