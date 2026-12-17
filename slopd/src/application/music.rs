//! Playback-state polling and change publication; music owns players and transitions.
//! The poll runs only while a root client (the only audio reader) is connected: each poll
//! may query tmux and dial ncspot (SW-638).
use super::Services;
use std::sync::Arc;
use std::time::Duration;

/// Poll period while something plays, so titles and progress stay current.
const PLAYING_PERIOD: Duration = Duration::from_millis(500);
/// Poll period while paused, stopped or idle. Changes made through SlopWorld wake the
/// poll at once; only changes made inside the ncspot terminal wait this long.
const IDLE_PERIOD: Duration = Duration::from_secs(2);

impl Services {
    /// Schedule combined player-state publication without coupling audio output to events.
    pub(crate) fn spawn_music_poll(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let services = self.clone();
        tokio::spawn(async move {
            let mut viewers = services.root_viewers.subscribe();
            let mut last = None;
            loop {
                // One poll at startup and one after the last viewer leaves, so a recovered
                // player is checked and a volume chosen just before disconnecting is applied.
                let playing = services.publish_music_if_changed(&mut last).await;
                if *viewers.borrow_and_update() == 0 {
                    // A connecting client reads state in its initial snapshot; polling resumes
                    // here for changes after it.
                    if viewers.wait_for(|viewers| *viewers > 0).await.is_err() {
                        return;
                    }
                    continue;
                }
                let period = if playing { PLAYING_PERIOD } else { IDLE_PERIOD };
                tokio::select! {
                    () = tokio::time::sleep(period) => {}
                    () = services.music.changed() => {}
                    _ = viewers.wait_for(|viewers| *viewers == 0) => {}
                }
            }
        })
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
