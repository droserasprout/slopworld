//! One-time pairing codes and revocable browser leases. Restart retires both.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

use crate::shared::wire;

const CODE_TTL: Duration = Duration::from_secs(300);
pub(crate) const SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const MAX_CODES: usize = 64;
const MAX_SESSIONS: usize = 128;

#[derive(Clone, Debug)]
pub(crate) struct BrowserLease {
    expires: Instant,
    active: watch::Receiver<bool>,
}

impl BrowserLease {
    pub(crate) fn is_valid(&self) -> bool {
        *self.active.borrow() && self.active.has_changed().is_ok() && Instant::now() < self.expires
    }

    pub(crate) async fn invalidated(&self) {
        let mut active = self.active.clone();
        tokio::select! {
            _ = active.wait_for(|active| !*active) => {}
            () = tokio::time::sleep_until(self.expires) => {}
        }
    }
}

struct Session {
    metadata: wire::BrowserSession,
    expires: Instant,
    active: watch::Sender<bool>,
}

#[derive(Default)]
struct State {
    generation: u64,
    codes: HashMap<String, Instant>,
    sessions: HashMap<String, Session>,
}

#[derive(Default)]
pub(crate) struct BrowserSessions(Mutex<State>);

impl State {
    fn refresh(&mut self, generation: u64) -> Option<()> {
        // A delayed request must never invalidate credentials issued by a newer epoch.
        if generation < self.generation {
            return None;
        }
        if generation > self.generation {
            *self = Self {
                generation,
                ..Self::default()
            };
        }
        let now = Instant::now();
        self.codes.retain(|_, expiry| *expiry > now);
        self.sessions.retain(|_, session| session.expires > now);
        Some(())
    }
}

impl BrowserSessions {
    pub(crate) fn mint(&self, generation: u64) -> Option<String> {
        let mut state = self.0.lock().ok()?;
        state.refresh(generation)?;
        if state.codes.len() >= MAX_CODES {
            return None;
        }
        let code = uuid::Uuid::new_v4().simple().to_string();
        state.codes.insert(code.clone(), Instant::now() + CODE_TTL);
        Some(code)
    }

    pub(crate) fn exchange(&self, generation: u64, code: &str, label: &str) -> Option<String> {
        let mut state = self.0.lock().ok()?;
        state.refresh(generation)?;
        if state.sessions.len() >= MAX_SESSIONS {
            return None;
        }
        state.codes.remove(code)?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let (active, _) = watch::channel(true);
        state.sessions.insert(
            token.clone(),
            Session {
                expires: Instant::now() + SESSION_TTL,
                active,
                metadata: wire::BrowserSession {
                    id: uuid::Uuid::new_v4().simple().to_string(),
                    label: label
                        .chars()
                        .filter(|ch| !ch.is_control())
                        .take(128)
                        .collect(),
                    created_ms: crate::clock::unix_ms(),
                },
            },
        );
        Some(token)
    }

    pub(crate) fn resolve(&self, generation: u64, token: &str) -> Option<BrowserLease> {
        let mut state = self.0.lock().ok()?;
        state.refresh(generation)?;
        let session = state.sessions.get(token)?;
        Some(BrowserLease {
            expires: session.expires,
            active: session.active.subscribe(),
        })
    }

    pub(crate) fn list(&self, generation: u64) -> Option<Vec<wire::BrowserSession>> {
        let mut state = self.0.lock().ok()?;
        state.refresh(generation)?;
        let mut sessions: Vec<_> = state
            .sessions
            .values()
            .map(|s| s.metadata.clone())
            .collect();
        sessions.sort_by(|a, b| (a.created_ms, &a.id).cmp(&(b.created_ms, &b.id)));
        Some(sessions)
    }

    pub(crate) fn revoke(&self, generation: u64, id: &str) -> bool {
        let Ok(mut state) = self.0.lock() else {
            return false;
        };
        if state.refresh(generation).is_none() {
            return false;
        }
        let token = state
            .sessions
            .iter()
            .find(|(_, session)| session.metadata.id == id)
            .map(|(token, _)| token.clone());
        if let Some(session) = token.and_then(|token| state.sessions.remove(&token)) {
            session.active.send_replace(false);
            return true;
        }
        false
    }
}

#[cfg(test)]
#[path = "browser_sessions_tests.rs"]
mod tests;
