//! Emulator frames, state transitions, and session-down cleanup.

use super::super::lifecycle::stop::DetachCause;
use super::super::notices::SessionNotice;
use super::*;
use crate::clock::unix_ms;
use crate::session::session_state::{ActivityRecord, classify_activity};

// Effects leave the live lock before any event publication or persistence; only the
// needs-input prompt steps (`LivePrompts`) raise and resolve their entries under it.
#[derive(Default)]
pub(super) struct FrameEffects {
    screen: Option<ScreenView>,
    activity: Option<ActivityRecord>,
    announce: bool,
    title_moved: bool,
    title_mark: Option<TitleMark>,
    notices: Vec<SessionNotice>,
    /// A new run's first frame: an earlier exit notice no longer applies.
    revived: bool,
}

#[cfg(test)]
impl FrameEffects {
    pub(super) fn screen(&self) -> Option<&ScreenView> {
        self.screen.as_ref()
    }

    pub(super) fn take_notices(&mut self) -> Vec<SessionNotice> {
        std::mem::take(&mut self.notices)
    }
}

pub(super) enum FrameCommit {
    Superseded,
    Reclassify(Frame),
    Applied(FrameEffects),
}

impl FrameDelta {
    fn needs_commit(&self, previous: &FrameSnapshot) -> bool {
        self.screen_changed || self.next_state != previous.state || self.bell
    }
}

/// Mark a changed title tmux may not hold; unmark when the previous one was marked.
/// The first frame after attachment was seeded from tmux's answer, so it is not a change.
fn title_mark(
    tmux: &crate::tmux::Tmux,
    previous: &FrameSnapshot,
    title: &str,
) -> Option<TitleMark> {
    if previous.initial || title == previous.meta.title {
        None
    } else if tmux.title_needs_mark(title) {
        Some(TitleMark::Mark(title.to_owned()))
    } else if tmux.title_needs_mark(&previous.meta.title) {
        Some(TitleMark::Unmark)
    } else {
        None
    }
}

impl SessionRuntime {
    pub async fn screen(&self, name: &str) -> Option<ScreenView> {
        self.live.read().await.get(name)?.screen.clone()
    }

    #[cfg(test)]
    pub(crate) async fn set_bell_for_test(&self, name: &str, bell: bool) {
        if let Some(l) = self.live.write().await.get_mut(name) {
            l.bell = bell;
        }
    }

    #[cfg(test)]
    pub(crate) async fn bell_for_test(&self, name: &str) -> bool {
        self.live.read().await.get(name).is_some_and(|l| l.bell)
    }

    pub async fn clear_bell(self: &Arc<Self>, name: &str) {
        {
            let mut live = self.live.write().await;
            match live.get_mut(name) {
                Some(l) if l.bell => l.bell = false,
                _ => return,
            }
        }
        self.announce_sessions().await;
    }

    pub(crate) async fn render_and_broadcast(&self, name: &str, emu: &Mutex<SessionEmu>) {
        let _perf = crate::perf::timer("frame");
        let started = crate::perf::enabled().then(std::time::Instant::now);
        let captured_at = crate::latency::enabled().then(crate::latency::now);
        let gate = {
            let live = self.live.read().await;
            let Some(current) = live.get(name) else {
                return;
            };
            if !current
                .capture
                .emu
                .as_ref()
                .is_some_and(|current| std::ptr::eq(current.as_ref(), emu))
            {
                return;
            }
            current.capture.render.clone()
        };
        let rendering = gate.lock().await;
        let Some(previous) = self.frame_snapshot(name).await else {
            return;
        };
        // Verify again after waiting for the prior capture to commit.
        if !self
            .live
            .read()
            .await
            .get(name)
            .and_then(|live| live.capture.emu.as_ref())
            .is_some_and(|current| std::ptr::eq(current.as_ref(), emu))
        {
            return;
        }
        // The resize renders once the mirror matches; rendering now would pair the new
        // dimensions with old rows. A snapshot taken before publication fails `owns`.
        if previous.sizing {
            return;
        }
        // Release the emulator lock before classification or publication can await.
        let frame = match emu.lock() {
            Ok(mut e) => e.render(),
            Err(_) => return,
        };
        let effects = self
            .apply_captured_frame(name, frame, captured_at, previous)
            .await;
        drop(rendering);
        if let Some(effects) = effects {
            self.publish_frame_effects(name, effects).await;
        }
        if let Some(started) = started {
            tracing::debug!(
                target: "slopd::perf",
                lane = "frame",
                session = name,
                elapsed_us = crate::clock::duration_us(started.elapsed()),
                "render and apply frame"
            );
        }
    }

    /// Compare and classify outside the live write lock; commit rechecks the snapshot.
    pub(super) fn frame_delta(&self, previous: &FrameSnapshot, frame: &Frame) -> FrameDelta {
        let content_hash = frame.content_hash;
        let meta = FrameMeta {
            cursor_shape: frame.cursor_shape,
            cursor_blink: frame.cursor_blink,
            app_mouse: frame.app_mouse,
            app_drag: frame.app_drag,
            alt_screen: frame.alt_screen,
            title: frame.title.clone(),
        };
        let content_changed = previous.initial || content_hash != previous.content_hash;
        let cursor_changed = !previous.initial && (frame.cx, frame.cy) != previous.cursor;
        let metadata_changed = !previous.initial && meta != previous.meta;
        // Cursor-only changes redraw the pane without resetting its activity clock.
        let activity_changed = previous.initial
            || frame.activity_hash != previous.activity_hash
            || meta.app_mouse != previous.meta.app_mouse
            || meta.app_drag != previous.meta.app_drag
            || meta.alt_screen != previous.meta.alt_screen
            || meta.title != previous.meta.title;
        // History can grow or clear without changing the viewport. Publish its
        // extent and advance the sequence so scroll caches cannot reuse old rows.
        let screen_changed = previous.dimensions_changed
            || content_changed
            || cursor_changed
            || metadata_changed
            || frame.history != previous.history;
        crate::perf::count(
            if content_changed {
                "frame-content-changed"
            } else {
                "frame-content-unchanged"
            },
            1,
        );
        // Preserve adopted state on the first frame; subsequent activity uses the clock.
        let next_state = if previous.initial {
            if previous.state == State::Down {
                State::Working
            } else {
                previous.state
            }
        } else {
            classify_activity(
                activity_changed,
                previous.activity_at,
                previous.idle,
                tokio::time::Instant::now(),
            )
        };

        FrameDelta {
            content_hash,
            activity_hash: frame.activity_hash,
            activity_changed,
            // A render at new dimensions hashes a different row count without any output.
            output_changed: !previous.initial
                && !previous.dimensions_changed
                && frame.activity_hash != previous.activity_hash,
            screen_changed,
            next_state,
            title_moved: meta.title != previous.meta.title,
            title_mark: title_mark(&self.tmux, previous, &meta.title),
            bell: frame.bell,
        }
    }

    #[cfg(test)]
    pub(crate) async fn apply_frame(&self, name: &str, frame: Frame) {
        if let Some(previous) = self.frame_snapshot(name).await
            && let Some(effects) = self.apply_captured_frame(name, frame, None, previous).await
        {
            self.publish_frame_effects(name, effects).await;
        }
    }

    pub(super) async fn apply_captured_frame(
        &self,
        name: &str,
        mut frame: Frame,
        captured_at: Option<u64>,
        mut previous: FrameSnapshot,
    ) -> Option<FrameEffects> {
        loop {
            let delta = self.frame_delta(&previous, &frame);
            if !delta.needs_commit(&previous) {
                return None;
            }
            #[cfg(test)]
            {
                let pause = self.frame_commit_pause.lock().unwrap().take();
                if let Some((reached, release)) = pause {
                    reached.notify_one();
                    release.notified().await;
                }
            }
            match self
                .commit_frame(name, &previous, frame, delta, captured_at)
                .await
            {
                FrameCommit::Superseded => return None,
                FrameCommit::Reclassify(captured) => {
                    frame = captured;
                    let live = self.live.read().await;
                    let current = live.get(name)?;
                    // Only classification may refresh; retain the capture owner and order.
                    if !previous.owns(current) {
                        return None;
                    }
                    previous = FrameSnapshot::from_live(current);
                }
                FrameCommit::Applied(effects) => return Some(effects),
            }
        }
    }

    pub(super) async fn frame_snapshot(&self, name: &str) -> Option<FrameSnapshot> {
        self.live
            .read()
            .await
            .get(name)
            .map(FrameSnapshot::from_live)
    }

    /// Validate and mutate under one live lock, leaving all external effects to the caller.
    pub(super) async fn commit_frame(
        &self,
        name: &str,
        previous: &FrameSnapshot,
        frame: Frame,
        delta: FrameDelta,
        captured_at: Option<u64>,
    ) -> FrameCommit {
        let mut live = self.live.write().await;
        let Some(l) = live.get_mut(name) else {
            return FrameCommit::Superseded;
        };
        // A newer run or frame makes this capture obsolete.
        if !previous.owns(l) {
            // The bell went to this capture only; a newer frame supersedes just the rows.
            if delta.bell && !l.bell && previous.same_mirror(l) {
                return FrameCommit::Applied(FrameEffects {
                    announce: true,
                    notices: self.latch_bell(name, l).into_iter().collect(),
                    ..FrameEffects::default()
                });
            }
            return FrameCommit::Superseded;
        }
        // State decay invalidates classification, not terminal output.
        if l.state != previous.state {
            return FrameCommit::Reclassify(frame);
        }

        let mut effects = FrameEffects {
            title_mark: delta.title_mark.clone(),
            ..FrameEffects::default()
        };
        // A label hides terminal title animation from the session list.
        let shown_before = delta
            .title_moved
            .then(|| super::super::views::shown_title(l).to_owned());
        if delta.screen_changed {
            effects.screen = Some(commit_screen(l, name, previous, frame, &delta, captured_at));
        }
        effects
            .notices
            .extend(SessionNotice::turn_end(name, l, delta.next_state));
        effects.revived = previous.state == State::Down && delta.next_state != State::Down;
        // An agent producing output again after going idle has had its input request
        // answered; a title change alone is no answer, even when it makes the agent
        // Working before the output comes. Before this frame's own bell latches below, so
        // a bell that comes with the work still raises its notice.
        if previous.state == State::Idle {
            l.went_idle = true;
        }
        let resumed = matches!(l.role, SessionRole::Agent(_))
            && l.went_idle
            && delta.next_state == State::Working
            && delta.output_changed;
        if delta.output_changed {
            l.went_idle = false;
        }
        if resumed {
            // Every prompt rung so far, including one whose notice is still publishing,
            // which then raises none. Resolved under this lock, like every prompt step;
            // a later bell has its own prompt and keeps its entry.
            let prompts = self.prompts(name, l);
            if let Some(prompt) = prompts.pending()
                && let (Some(entry), _) = prompts.answer(prompt)
            {
                self.notifications.resolve_ids(&[entry]);
            }
        }
        if resumed && l.bell {
            l.bell = false;
            effects.announce = true;
        }
        if l.set_state(delta.next_state) {
            effects.announce = true;
            // Temporary sessions have no durable activity record.
            if l.role.is_durable_agent() {
                effects.activity = Some(ActivityRecord::from_live(l));
            }
        }
        // Listed titles and newly latched bells must also reach inactive tabs.
        effects.title_moved =
            shown_before.is_some_and(|before| before != super::super::views::shown_title(l));
        if delta.bell && !l.bell {
            effects.announce = true;
            effects.notices.extend(self.latch_bell(name, l));
        }
        FrameCommit::Applied(effects)
    }

    /// Latch a new bell. An agent's numbers a needs-input prompt and raises its notice; a
    /// host shell's only latches, so its input never answers or clears it.
    fn latch_bell(&self, name: &str, l: &mut Live) -> Option<SessionNotice> {
        l.bell = true;
        if !matches!(l.role, SessionRole::Agent(_)) {
            return None;
        }
        let prompt = self.prompts(name, l).ring();
        SessionNotice::bell(name, l, prompt)
    }

    pub(super) async fn publish_frame_effects(&self, name: &str, effects: FrameEffects) {
        // Only subscribed panes stream frames: the shared event ring must not fill with
        // frames every socket discards. The retained screen is already committed, and a
        // subscriber registers its watch before reading it, so a frame skipped here is
        // the one that subscriber reads.
        if let Some(screen) = effects.screen.filter(|_| self.watched(name)) {
            crate::perf::count("frame-screen-events", 1);
            self.emit(Event::Screen { screen });
        }
        // Publish the screen before awaiting tmux; disk fallback writes are queued.
        if let Some(activity) = effects.activity {
            self.persist_activity(name, activity).await;
        }
        // A list carries every title; a title move alone sends only the moved titles.
        if effects.announce {
            self.announce_sessions().await;
        } else if effects.title_moved {
            let moved = self.title_pushes.moved(name, tokio::time::Instant::now());
            self.announce_titles(moved).await;
        }
        // Keep tmux's recovery title in step where it cannot hold the title itself.
        let marked = match &effects.title_mark {
            Some(TitleMark::Mark(title)) => self.tmux.mark_title(name, title).await,
            Some(TitleMark::Unmark) => self.tmux.unmark_title(name).await,
            None => Ok(()),
        };
        if let Err(error) = marked {
            tracing::debug!("title mark for {name}: {error:#}");
        }
        if effects.revived {
            self.notifications.clear_kinds(
                name,
                &[crate::application::notifications::NotificationKind::SessionDied],
            );
        }
        // After the session list, so a client can name the session it points at.
        for notice in effects.notices {
            self.raise_session_notice(notice).await;
        }
    }

    /// Raise a needs-input notice for `prompt` when it is still the row's newest prompt
    /// and unanswered: a delayed publication of an older prompt, or of one the user
    /// answered after its screen went out, raises nothing. The settings are read first, so
    /// the final check, the raise and the entry's registration share one live-lock
    /// critical section with delivery and resumed work, and cancellation before it
    /// leaves nothing behind.
    pub(in crate::session) async fn raise_prompt(
        &self,
        prompt: &PromptRef,
        draft: crate::application::notifications::NotificationDraft,
    ) {
        let settings = self
            .config_authority
            .read_config()
            .await
            .daemon
            .notifications
            .clone();
        let name = draft.session.clone();
        let mut live = self.live.write().await;
        let Some(l) = live.get_mut(&name).filter(|l| prompt.names(l)) else {
            return;
        };
        let prompts = self.prompts(&name, l);
        if !prompts.may_raise(prompt.id) {
            return;
        }
        // Only a persistent Inbox entry is tracked: an OS-only notice is transient, and
        // tracking its ID would leave the session's pending entry untracked.
        if let Some(entry) = self.notifications.raise(&settings, draft)
            && self.notifications.needs_input(&name) == Some(entry)
        {
            prompts.raised(prompt.id, entry);
        }
    }

    pub(crate) async fn mark_down(self: &Arc<Self>, name: &str, reader_token: &Arc<()>) {
        self.session_operation(self.mark_down_inner(name, reader_token))
            .await
    }

    async fn mark_down_inner(self: &Arc<Self>, name: &str, reader_token: &Arc<()>) {
        let terminal = self.terminal_boundary(name).write_owned().await;
        self.mark_down_with_terminal(name, reader_token, &terminal)
            .await;
    }

    /// Startup failure already owns this name's terminal writer. Keep that
    /// protection through cleanup without recursively acquiring the same lock.
    pub(in crate::session) async fn mark_down_with_terminal(
        self: &Arc<Self>,
        name: &str,
        reader_token: &Arc<()>,
        _terminal: &tokio::sync::OwnedRwLockWriteGuard<()>,
    ) {
        let plan = {
            let mut live = self.live.write().await;
            // The token prevents an old reader from detaching its replacement.
            self.detach_live_locked(
                &mut live,
                name,
                &DetachCause::ProcessExit {
                    reader_token: reader_token.clone(),
                },
            )
        };
        if let Some(plan) = plan {
            // Worker persistence errors remain queued for maintenance.
            drop(self.execute_cleanup(plan).await);
        }
    }
}

/// Update presentation and activity clocks while the caller holds the live write lock.
fn commit_screen(
    live: &mut Live,
    name: &str,
    previous: &FrameSnapshot,
    frame: Frame,
    delta: &FrameDelta,
    captured_at: Option<u64>,
) -> ScreenView {
    live.hash = delta.content_hash;
    live.activity_hash = delta.activity_hash;
    live.seq += 1;
    if delta.activity_changed && !previous.initial {
        live.last_change = unix_ms();
        live.activity_at = Some(tokio::time::Instant::now());
    } else if previous.initial {
        // Start a fresh activity timeout without changing the restored state_since.
        live.last_change = if delta.next_state == State::Idle {
            0
        } else {
            unix_ms()
        };
        live.activity_at = (delta.next_state != State::Idle).then(tokio::time::Instant::now);
    }
    let mut view = ScreenView::from_frame(
        FrameViewArgs {
            name,
            seq: live.seq,
            cols: previous.cols,
            rows: previous.rows,
            off: 0,
            history: frame.history,
            scrolled: frame.scrolled,
            request_id: 0,
        },
        frame,
    );
    // The retained screen omits traces: a later subscribe or scroll must not resend them.
    live.screen = Some(view.clone());
    if let Some(at) = captured_at {
        // Associate input latency with the committed run and frame sequence.
        view.input_timings = live.input.traces.capture(live.run_id, live.seq, at);
    }
    view
}
