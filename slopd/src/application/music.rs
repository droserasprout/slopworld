//! Playback-state polling and change publication; music owns players and transitions.
//! The poll runs only while a root client (the only audio reader) is connected, or with
//! backoff while ncspot has yet to take a chosen volume: each poll may query tmux and
//! dial ncspot (SW-638).
use super::Services;
use std::sync::Arc;
use std::time::Duration;

/// Poll period while something plays, so titles and progress stay current.
const PLAYING_PERIOD: Duration = Duration::from_millis(500);
/// Poll period while paused, stopped or idle. Changes made through SlopWorld wake the
/// poll at once; only changes made inside the ncspot terminal wait this long.
const IDLE_PERIOD: Duration = Duration::from_secs(2);
/// With no viewer, a volume ncspot has not taken yet (its socket appears only after login)
/// is retried from this delay, doubling up to `PENDING_VOLUME_MAX_DELAY`, this many times.
const PENDING_VOLUME_FIRST_DELAY: Duration = Duration::from_secs(1);
const PENDING_VOLUME_MAX_DELAY: Duration = Duration::from_secs(30);
const PENDING_VOLUME_RETRIES: u32 = 12;

impl Services {
    /// Schedule combined player-state publication without coupling audio output to events.
    pub(crate) fn spawn_music_poll(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let services = self.clone();
        tokio::spawn(async move {
            let mut viewers = services.root_viewers.subscribe();
            let mut last = None;
            let mut retries = 0;
            loop {
                // One poll at startup and one after the last viewer leaves, so a recovered
                // player is checked and a volume chosen just before disconnecting is applied.
                let playing = services.publish_music_if_changed(&mut last).await;
                if *viewers.borrow_and_update() == 0 {
                    // A connecting client reads state in its initial snapshot; polling resumes
                    // here for changes after it.
                    if !services.park_music_poll(&mut viewers, &mut retries).await {
                        return;
                    }
                    continue;
                }
                retries = 0;
                let period = if playing { PLAYING_PERIOD } else { IDLE_PERIOD };
                tokio::select! {
                    () = tokio::time::sleep(period) => {}
                    () = services.music.changed() => {}
                    _ = viewers.wait_for(|viewers| *viewers == 0) => {}
                }
            }
        })
    }

    /// Waits while no root client is connected; returns whether to poll again (false once
    /// the daemon drops its viewer count). A volume the player has not taken yet is
    /// retried with backoff, and a change made meanwhile (or a permit left by one made
    /// after the last poll) polls at once if it leaves one pending.
    async fn park_music_poll(
        &self,
        viewers: &mut tokio::sync::watch::Receiver<usize>,
        retries: &mut u32,
    ) -> bool {
        loop {
            let retry = (*retries < PENDING_VOLUME_RETRIES && self.music.volume_pending().await)
                .then(|| {
                    PENDING_VOLUME_FIRST_DELAY
                        .saturating_mul(1 << (*retries).min(16))
                        .min(PENDING_VOLUME_MAX_DELAY)
                });
            // Each branch yields plain values: a held `watch::Ref` would make the task !Send.
            tokio::select! {
                connected = async { viewers.wait_for(|viewers| *viewers > 0).await.is_ok() } => {
                    return connected;
                }
                () = self.music.changed() => *retries = 0,
                () = async {
                    match retry {
                        Some(delay) => tokio::time::sleep(delay).await,
                        None => std::future::pending().await,
                    }
                } => {
                    *retries += 1;
                    return true;
                }
            }
            // A change polls at once only when it left a volume to apply.
            if self.music.volume_pending().await {
                return true;
            }
        }
    }

    /// Publishes the current state when it differs from `last`; returns whether it plays.
    async fn publish_music_if_changed(&self, last: &mut Option<crate::audio::AudioState>) -> bool {
        let now = self.music.poll().await;
        let playing = now.playing;
        if last.as_ref() != Some(&now) {
            *last = Some(now.clone());
            self.emit(crate::application::Event::Audio { audio: now });
        }
        playing
    }
}

#[cfg(test)]
#[path = "music_tests.rs"]
mod tests;
