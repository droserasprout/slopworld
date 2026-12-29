//! One-time pairing codes and revocable browser leases. Codes live in memory only;
//! sessions persist across restarts in a private file that holds token hashes, never
//! tokens. Each session remembers the root token it was paired under, so rotating the
//! root token revokes every browser, also when the rotation happens while the daemon
//! is down. Cookie transport and origin policy belong to `api/browser_auth.rs`.
//! Saving the file syncs it. The per-request cookie check (`admit`) never waits for that
//! write; the other changes run whole on the blocking pool through `off_runtime`.
//! A lease slides: a request that can carry a fresh cookie back renews a session past half
//! its TTL, so only a browser left unused for `SESSION_TTL` has to pair again.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rand::Rng;
use tokio::sync::watch;
use tokio::time::Instant;

use crate::digest::sha256_hex;
use crate::shared::wire;

const CODE_TTL: Duration = Duration::from_secs(300);
/// How long a session lives without being renewed; see `Expiry::renewable`.
pub(crate) const SESSION_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const MAX_CODES: usize = 64;
const MAX_SESSIONS: usize = 128;
/// Pairing codes are this many decimal digits: short enough to type on a phone.
const CODE_DIGITS: u32 = 6;
/// Wrong codes in a row before every outstanding code is withdrawn. With a
/// million codes this bounds a guesser to a few tries per code the owner mints.
const MAX_FAILURES: u32 = 5;
const FILE_VERSION: u32 = 2;

/// What a paired browser holds. The cookie reaches every port of the host name; the
/// proof stays in the pairing origin's storage, so the cookie alone opens only the
/// element routes (see `api::browser_auth`).
#[derive(Debug)]
pub(crate) struct Pairing {
    pub(crate) cookie: String,
    pub(crate) proof: String,
}

/// What `BrowserSessions::admit` asks of the origin-bound proof.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ProofCheck<'a> {
    /// Element routes, which cannot send it.
    Exempt,
    Presented(&'a str),
    /// Required, but the request carries none.
    Missing,
}

/// Why `BrowserSessions::admit` found no session; the client tells the user which.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdmitRefused {
    /// No live session holds the cookie: never paired, expired, revoked, or dropped by a
    /// root token rotation. The store keeps no record of ended sessions to tell these apart.
    NoSession,
    /// A live session holds the cookie but the request lacks its proof, as when the
    /// browser evicted its storage (iOS Safari does after days without a visit).
    ProofMissing,
}

/// When a session ends unless renewed.
#[derive(Clone, Copy, Debug)]
struct Expiry {
    at: Instant,
    /// Wall-clock expiry: the monotonic `at` stops while the host sleeps.
    at_ms: u64,
}

impl Expiry {
    fn fresh() -> Self {
        Self {
            at: Instant::now() + SESSION_TTL,
            at_ms: crate::clock::unix_ms()
                .saturating_add(u64::try_from(SESSION_TTL.as_millis()).unwrap_or(u64::MAX)),
        }
    }

    fn live(self) -> bool {
        Instant::now() < self.at && crate::clock::unix_ms() < self.at_ms
    }

    /// Past half its TTL. Renewing only then keeps the sessions file from being
    /// rewritten on every request.
    fn renewable(self) -> bool {
        let half = u64::try_from((SESSION_TTL / 2).as_millis()).unwrap_or(u64::MAX);
        self.at_ms.saturating_sub(crate::clock::unix_ms()) < half
    }
}

/// A request's hold on a session. Every lease of a session watches the session's
/// current expiry, so a renewal reaches open sockets and a revocation ends them.
#[derive(Clone, Debug)]
pub(crate) struct BrowserLease {
    /// The session's public ID, by which a listing marks the caller's own.
    session: String,
    /// `None` once the session is revoked, expired or dropped by a root rotation.
    expiry: watch::Receiver<Option<Expiry>>,
}

impl BrowserLease {
    pub(crate) fn session_id(&self) -> &str {
        &self.session
    }

    pub(crate) fn is_valid(&self) -> bool {
        // A dropped sender means the session is gone even if `None` was never sent.
        self.expiry.has_changed().is_ok() && self.expiry.borrow().is_some_and(Expiry::live)
    }

    pub(crate) async fn invalidated(&self) {
        let mut expiry = self.expiry.clone();
        loop {
            let Some(current) = *expiry.borrow_and_update() else {
                return;
            };
            tokio::select! {
                changed = expiry.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                () = tokio::time::sleep_until(current.at) => return,
            }
        }
    }
}

/// The session `BrowserSessions::admit` found for one of the presented tokens.
#[derive(Debug)]
pub(crate) struct Admission {
    pub(crate) lease: BrowserLease,
    /// The matching cookie token when this request renewed the session: the caller
    /// re-issues the cookie with it, so the browser's copy lives as long as the lease.
    pub(crate) renewed: Option<String>,
}

struct Session {
    metadata: wire::BrowserSession,
    /// Hash of the root token this browser was paired under.
    root: String,
    /// Hash of the origin-bound proof issued with the cookie.
    proof: String,
    expiry: Expiry,
    /// Publishes `expiry` to the session's leases; `None` ends them.
    leases: watch::Sender<Option<Expiry>>,
}

impl Session {
    fn new(metadata: wire::BrowserSession, root: String, proof: String, expiry: Expiry) -> Self {
        Self {
            metadata,
            root,
            proof,
            expiry,
            leases: watch::Sender::new(Some(expiry)),
        }
    }

    fn lease(&self) -> BrowserLease {
        BrowserLease {
            session: self.metadata.id.clone(),
            expiry: self.leases.subscribe(),
        }
    }

    fn renew(&mut self) {
        self.expiry = Expiry::fresh();
        self.leases.send_replace(Some(self.expiry));
    }

    fn end(&self) {
        self.leases.send_replace(None);
    }
}

#[derive(Default)]
struct State {
    generation: u64,
    codes: HashMap<String, Instant>,
    failures: u32,
    /// Sessions keyed by the hash of their cookie token.
    sessions: HashMap<String, Session>,
    /// Bumped by every change to `sessions` that the file must follow.
    revision: u64,
}

/// The on-disk form of the sessions; written whole after each change.
#[derive(serde::Serialize, serde::Deserialize)]
struct StoredSessions {
    version: u32,
    sessions: Vec<StoredSession>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredSession {
    token_sha256: String,
    proof_sha256: String,
    root_sha256: String,
    id: String,
    label: String,
    created_ms: u64,
    expires_ms: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PairingRefused {
    Rejected,
    Full,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Revocation {
    Revoked,
    Missing,
    /// Revoked in memory only; a restart would restore it.
    Unsaved,
}

/// A snapshot of the sessions taken under the state lock and written after it.
struct Persist {
    revision: u64,
    text: String,
}

#[derive(Default)]
pub(crate) struct BrowserSessions {
    state: Mutex<State>,
    /// The sessions file, or none for a store that lives in memory (tests).
    writer: Option<Arc<Writer>>,
}

/// Owns the sessions file; detached writes may finish in any order.
struct Writer {
    path: PathBuf,
    /// Serializes writers and holds the last revision written, so a slow writer
    /// never replaces a newer snapshot with an older one.
    written: Mutex<u64>,
}

impl Writer {
    /// Skips a stale snapshot; returns whether the file holds this one or a newer one.
    fn write(&self, plan: &Persist) -> bool {
        let Ok(mut written) = self.written.lock() else {
            return false;
        };
        if plan.revision <= *written {
            return true;
        }
        match crate::paths::write_atomic(&self.path, &plan.text) {
            Ok(()) => {
                *written = plan.revision;
                true
            }
            Err(error) => {
                tracing::warn!(path = %self.path.display(), error = %format_args!("{error:#}"), "cannot save browser sessions");
                false
            }
        }
    }
}

impl State {
    fn refresh(&mut self, generation: u64) -> Option<()> {
        // A delayed request must never invalidate credentials issued by a newer epoch.
        if generation < self.generation {
            return None;
        }
        if generation > self.generation {
            let sessions = std::mem::take(&mut self.sessions);
            for session in sessions.values() {
                session.end();
            }
            *self = Self {
                generation,
                revision: self.revision + u64::from(!sessions.is_empty()),
                ..Self::default()
            };
        }
        let now = Instant::now();
        self.codes.retain(|_, expiry| *expiry > now);
        self.sessions.retain(|_, session| {
            let alive = session.expiry.live();
            if !alive {
                session.end();
            }
            alive
        });
        Some(())
    }

    fn snapshot(&self) -> StoredSessions {
        let mut sessions: Vec<_> = self
            .sessions
            .iter()
            .map(|(token_sha256, session)| StoredSession {
                token_sha256: token_sha256.clone(),
                proof_sha256: session.proof.clone(),
                root_sha256: session.root.clone(),
                id: session.metadata.id.clone(),
                label: session.metadata.label.clone(),
                created_ms: session.metadata.created_ms,
                expires_ms: session.expiry.at_ms,
            })
            .collect();
        sessions.sort_by(|a, b| (a.created_ms, &a.id).cmp(&(b.created_ms, &b.id)));
        StoredSessions {
            version: FILE_VERSION,
            sessions,
        }
    }

    fn new_code(&self) -> String {
        let mut rng = rand::thread_rng();
        loop {
            let code = format!(
                "{:0width$}",
                rng.gen_range(0..10u32.pow(CODE_DIGITS)),
                width = CODE_DIGITS as usize
            );
            if !self.codes.contains_key(&code) {
                return code;
            }
        }
    }
}

impl BrowserSessions {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            writer: Some(Arc::new(Writer {
                path,
                written: Mutex::new(0),
            })),
            ..Self::default()
        }
    }

    /// Load the saved sessions at startup. Sessions paired under another root token
    /// and expired ones are dropped, and the file is rewritten without them.
    pub(crate) fn restore(&self, root_token: &str) {
        let Some(path) = self.writer.as_ref().map(|writer| &writer.path) else {
            return;
        };
        let stored = match std::fs::read_to_string(path) {
            Ok(text) => match serde_json::from_str::<StoredSessions>(&text) {
                Ok(stored) if stored.version == FILE_VERSION => stored,
                Ok(_) | Err(_) => {
                    tracing::warn!(path = %path.display(), "ignoring unreadable browser sessions");
                    return;
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                tracing::warn!(path = %path.display(), %error, "cannot read browser sessions");
                return;
            }
        };
        let root = sha256_hex(root_token);
        let now_ms = crate::clock::unix_ms();
        let total = stored.sessions.len();
        let persist = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            for record in stored.sessions {
                if record.root_sha256 != root || record.expires_ms <= now_ms {
                    continue;
                }
                let expiry = Expiry {
                    at: Instant::now() + Duration::from_millis(record.expires_ms - now_ms),
                    at_ms: record.expires_ms,
                };
                let metadata = wire::BrowserSession {
                    id: record.id,
                    label: record.label,
                    created_ms: record.created_ms,
                    current: false,
                };
                state.sessions.insert(
                    record.token_sha256,
                    Session::new(metadata, record.root_sha256, record.proof_sha256, expiry),
                );
            }
            if state.sessions.len() == total {
                None
            } else {
                state.revision += 1;
                self.plan(&state)
            }
        };
        self.persist(persist);
    }

    pub(crate) fn mint(&self, generation: u64) -> Option<String> {
        let (code, persist) = {
            let mut state = self.state.lock().ok()?;
            let before = state.revision;
            state.refresh(generation)?;
            let persist = self.plan_if_changed(&state, before);
            let code = (state.codes.len() < MAX_CODES).then(|| {
                let code = state.new_code();
                state.codes.insert(code.clone(), Instant::now() + CODE_TTL);
                state.failures = 0;
                code
            });
            (code, persist)
        };
        self.persist(persist);
        code
    }

    /// Trade a pairing code for a cookie token and its proof, paired under `root_token`.
    pub(crate) fn exchange(
        &self,
        generation: u64,
        root_token: &str,
        code: &str,
        label: &str,
    ) -> Result<Pairing, PairingRefused> {
        let (token, persist) = {
            let mut state = self
                .state
                .lock()
                .map_err(|_poisoned| PairingRefused::Rejected)?;
            let before = state.revision;
            state.refresh(generation).ok_or(PairingRefused::Rejected)?;
            let token = Self::redeem(&mut state, root_token, code.trim(), label);
            (token, self.plan_if_changed(&state, before))
        };
        self.persist(persist);
        token
    }

    fn redeem(
        state: &mut State,
        root_token: &str,
        code: &str,
        label: &str,
    ) -> Result<Pairing, PairingRefused> {
        if state.sessions.len() >= MAX_SESSIONS {
            return Err(PairingRefused::Full);
        }
        if state.codes.remove(code).is_none() {
            state.failures += 1;
            if state.failures >= MAX_FAILURES {
                tracing::warn!("withdrawing browser pairing codes after repeated wrong codes");
                state.codes.clear();
                state.failures = 0;
            }
            return Err(PairingRefused::Rejected);
        }
        state.failures = 0;
        let pairing = Pairing {
            cookie: uuid::Uuid::new_v4().simple().to_string(),
            proof: uuid::Uuid::new_v4().simple().to_string(),
        };
        let metadata = wire::BrowserSession {
            id: uuid::Uuid::new_v4().simple().to_string(),
            label: label
                .chars()
                .filter(|ch| !ch.is_control())
                .take(128)
                .collect(),
            created_ms: crate::clock::unix_ms(),
            current: false,
        };
        state.sessions.insert(
            sha256_hex(&pairing.cookie),
            Session::new(
                metadata,
                sha256_hex(root_token),
                sha256_hex(&pairing.proof),
                Expiry::fresh(),
            ),
        );
        state.revision += 1;
        Ok(pairing)
    }

    /// The lease of the first session that holds one of `tokens`. A browser may send
    /// several cookie values of one name (a sibling port can plant more), so each is tried.
    /// Where `proof` is required it must match the one issued with the cookie. `renew`
    /// says the caller can re-issue the cookie; only then is a session past half its TTL
    /// extended.
    pub(crate) fn admit<'t>(
        &self,
        generation: u64,
        tokens: impl IntoIterator<Item = &'t str>,
        proof: ProofCheck<'_>,
        renew: bool,
    ) -> Result<Admission, AdmitRefused> {
        let proof = match proof {
            ProofCheck::Exempt => None,
            ProofCheck::Presented(proof) => Some(Some(sha256_hex(proof))),
            ProofCheck::Missing => Some(None),
        };
        let (admission, persist) = {
            let mut state = self
                .state
                .lock()
                .map_err(|_poisoned| AdmitRefused::NoSession)?;
            let before = state.revision;
            state.refresh(generation).ok_or(AdmitRefused::NoSession)?;
            let mut proof_refused = false;
            let found = tokens.into_iter().find_map(|token| {
                let key = sha256_hex(token);
                let session = state.sessions.get(&key)?;
                let proven = proof
                    .as_ref()
                    .is_none_or(|proof| proof.as_ref() == Some(&session.proof));
                proof_refused |= !proven;
                proven.then_some((key, token))
            });
            let admission = found
                .and_then(|(key, token)| {
                    let session = state.sessions.get_mut(&key)?;
                    let renewed = (renew && session.expiry.renewable()).then(|| {
                        session.renew();
                        token.to_owned()
                    });
                    let lease = session.lease();
                    if renewed.is_some() {
                        state.revision += 1;
                    }
                    Some(Admission { lease, renewed })
                })
                .ok_or(if proof_refused {
                    AdmitRefused::ProofMissing
                } else {
                    AdmitRefused::NoSession
                });
            (admission, self.plan_if_changed(&state, before))
        };
        // Every browser request comes through here, so it must not wait for the write.
        self.persist_detached(persist);
        admission
    }

    pub(crate) fn list(&self, generation: u64) -> Option<Vec<wire::BrowserSession>> {
        let (sessions, persist) = {
            let mut state = self.state.lock().ok()?;
            let before = state.revision;
            state.refresh(generation)?;
            let mut sessions: Vec<_> = state
                .sessions
                .values()
                .map(|s| s.metadata.clone())
                .collect();
            sessions.sort_by(|a, b| (a.created_ms, &a.id).cmp(&(b.created_ms, &b.id)));
            (sessions, self.plan_if_changed(&state, before))
        };
        self.persist(persist);
        Some(sessions)
    }

    pub(crate) fn revoke(&self, generation: u64, id: &str) -> Revocation {
        let (revoked, persist) = {
            let Ok(mut state) = self.state.lock() else {
                return Revocation::Missing;
            };
            let before = state.revision;
            if state.refresh(generation).is_none() {
                return Revocation::Missing;
            }
            let key = state
                .sessions
                .iter()
                .find(|(_, session)| session.metadata.id == id)
                .map(|(key, _)| key.clone());
            let revoked = key
                .and_then(|key| state.sessions.remove(&key))
                .is_some_and(|session| {
                    session.end();
                    true
                });
            if revoked {
                state.revision += 1;
            }
            (revoked, self.plan_if_changed(&state, before))
        };
        // Revocation answers a leaked cookie, so it must not quietly undo itself on restart.
        match (revoked, self.persist(persist)) {
            (false, _) => Revocation::Missing,
            (true, true) => Revocation::Revoked,
            (true, false) => Revocation::Unsaved,
        }
    }

    /// Moves every session's expiry `by` closer, as if that much time had passed.
    #[cfg(test)]
    pub(crate) fn age(&self, by: Duration) {
        let by_ms = u64::try_from(by.as_millis()).unwrap();
        let mut state = self.state.lock().unwrap();
        for session in state.sessions.values_mut() {
            session.expiry = Expiry {
                at: session.expiry.at - by,
                at_ms: session.expiry.at_ms - by_ms,
            };
            session.leases.send_replace(Some(session.expiry));
        }
    }

    fn plan_if_changed(&self, state: &State, before: u64) -> Option<Persist> {
        (state.revision != before)
            .then(|| self.plan(state))
            .flatten()
    }

    fn plan(&self, state: &State) -> Option<Persist> {
        self.writer.as_ref()?;
        let text = serde_json::to_string_pretty(&state.snapshot()).ok()?;
        Some(Persist {
            revision: state.revision,
            text,
        })
    }

    fn persist(&self, plan: Option<Persist>) -> bool {
        match (plan, &self.writer) {
            (Some(plan), Some(writer)) => writer.write(&plan),
            _ => true,
        }
    }

    /// Revisions keep a late write from replacing a newer snapshot.
    fn persist_detached(&self, plan: Option<Persist>) {
        let (Some(plan), Some(writer)) = (plan, &self.writer) else {
            return;
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                let writer = writer.clone();
                drop(runtime.spawn_blocking(move || writer.write(&plan)));
            }
            Err(_) => {
                writer.write(&plan);
            }
        }
    }
}

/// Run a store call that may save the sessions file on the blocking pool, never on a
/// runtime worker. `None` only if the call panicked. The call finishes, and its write
/// lands, even when the requester goes away.
pub(crate) async fn off_runtime<T: Send + 'static>(
    services: &Arc<super::Services>,
    call: impl FnOnce(&BrowserSessions) -> T + Send + 'static,
) -> Option<T> {
    let services = services.clone();
    tokio::task::spawn_blocking(move || call(&services.browser_sessions))
        .await
        .ok()
}

#[cfg(test)]
#[path = "browser_sessions_tests.rs"]
mod tests;
