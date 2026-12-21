//! Terminal input, emulator readers, screen frames and scroll capture.

use super::*;
use anyhow::anyhow;

mod exit;
mod images;

/// The input prompts (latched bells) of a live row and what answered them. A prompt is
/// numbered at the frame commit that latches its bell, before its screen is published, so
/// input the user sends on seeing that screen is tracked against it even while the
/// prompt's needs-input entry is still being raised. Delivered input and resumed work
/// answer prompts under the live lock; publication raises no entry for an answered prompt
/// and resolves one raised meanwhile.
#[derive(Default)]
pub(super) struct LivePrompts {
    /// The newest prompt numbered; 0: none yet.
    rung: u64,
    /// The newest prompt answered; every earlier one is answered too.
    answered: u64,
    /// The needs-input entry raised for an unanswered prompt, as (prompt, entry).
    entry: Option<(u64, u64)>,
}

impl LivePrompts {
    /// Number a newly latched bell's prompt.
    fn ring(&mut self) -> u64 {
        self.rung += 1;
        self.rung
    }

    /// The prompt input typed now answers once delivered: the newest one, when it is
    /// still unanswered.
    pub(super) fn pending(&self) -> Option<u64> {
        (self.rung > self.answered).then_some(self.rung)
    }

    /// Answer `prompt` and every earlier one. Returns the entry raised for one of them, to
    /// resolve after the lock, and whether no newer prompt is waiting (the bell latch then
    /// belongs to an answered prompt).
    fn answer(&mut self, prompt: u64) -> (Option<u64>, bool) {
        self.answered = self.answered.max(prompt);
        let entry = match self.entry {
            Some((raised, entry)) if raised <= self.answered => {
                self.entry = None;
                Some(entry)
            }
            _ => None,
        };
        (entry, self.answered >= self.rung)
    }

    fn is_answered(&self, prompt: u64) -> bool {
        prompt <= self.answered
    }

    /// The entry raised for `prompt`: kept for a later answer, or returned when the
    /// prompt was answered while it was being raised.
    fn raised(&mut self, prompt: u64, entry: u64) -> Option<u64> {
        if self.is_answered(prompt) {
            return Some(entry);
        }
        self.entry = Some((prompt, entry));
        None
    }
}

/// A title tmux may not hold itself is marked; a later title that it holds unmarks it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TitleMark {
    Mark(String),
    Unmark,
}

/// How the mirror took one pane event.
enum Fed {
    Output {
        redraw_clear: bool,
    },
    Exit,
    /// A panic while another task held the lock left the mirror unusable.
    Poisoned,
}

#[derive(Default, PartialEq, Eq)]
struct FrameMeta {
    cursor_shape: u8,
    cursor_blink: bool,
    app_mouse: bool,
    app_drag: bool,
    alt_screen: bool,
    title: String,
}

struct FrameSnapshot {
    identity: String,
    emu: Option<Arc<Mutex<SessionEmu>>>,
    content_hash: u64,
    activity_hash: u64,
    state: State,
    activity_at: Option<tokio::time::Instant>,
    // Idle decay window for an unchanged frame; only Working rows read their screen for it.
    idle: Duration,
    run_id: u64,
    seq: u64,
    history: u32,
    cursor: (u16, u16),
    meta: FrameMeta,
    cols: u16,
    rows: u16,
    initial: bool,
    dimensions_changed: bool,
    sizing: bool,
}

impl FrameSnapshot {
    fn owns(&self, live: &Live) -> bool {
        self.same_mirror(live)
            && self.seq == live.seq
            && (self.cols, self.rows) == (live.cols, live.rows)
    }

    fn same_mirror(&self, live: &Live) -> bool {
        self.identity == live.cfg.state_id
            && self.run_id == live.run_id
            && match (&self.emu, &live.capture.emu) {
                (Some(captured), Some(current)) => Arc::ptr_eq(captured, current),
                (None, None) => true,
                _ => false,
            }
    }

    fn from_live(l: &Live) -> Self {
        let (cursor, meta) = l
            .screen
            .as_ref()
            .map(|s| {
                (
                    (s.cx, s.cy),
                    FrameMeta {
                        cursor_shape: s.cursor_shape,
                        cursor_blink: s.cursor_blink,
                        app_mouse: s.app_mouse,
                        app_drag: s.app_drag,
                        alt_screen: s.alt_screen,
                        title: s.title.clone(),
                    },
                )
            })
            .unwrap_or_default();

        Self {
            identity: l.cfg.state_id.clone(),
            emu: l.capture.emu.clone(),
            content_hash: l.hash,
            activity_hash: l.activity_hash,
            state: l.state,
            activity_at: l.activity_at,
            idle: if l.state == State::Working {
                super::session_state::idle_window(l)
            } else {
                Duration::from_millis(super::session_state::IDLE_MS)
            },
            run_id: l.run_id,
            seq: l.seq,
            history: l.screen.as_ref().map_or(0, |screen| screen.history),
            cursor,
            meta,
            cols: l.cols,
            rows: l.rows,
            initial: l.screen.is_none(),
            dimensions_changed: l
                .screen
                .as_ref()
                .is_some_and(|s| (s.cols, s.rows) != (l.cols, l.rows)),
            sizing: l.capture.sizing,
        }
    }
}

struct FrameDelta {
    content_hash: u64,
    activity_hash: u64,
    activity_changed: bool,
    /// The screen's activity content changed since a previous frame: real output, not
    /// a title or mode change.
    output_changed: bool,
    screen_changed: bool,
    next_state: State,
    title_moved: bool,
    /// How tmux's title mark follows a mirror title change (`Tmux::mark_title`).
    title_mark: Option<TitleMark>,
    bell: bool,
}

mod frame;
mod input;
mod prompts;
mod reader;
mod scroll;
pub(super) use scroll::CachedScroll;

#[cfg(test)]
mod tests;
