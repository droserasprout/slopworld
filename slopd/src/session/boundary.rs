//! Serializes authorization/use with session identity changes.
//! Boundary wrappers acquire the session lock; their `_inner` helpers run with it held.
//! Other `_inner` helpers are ordinary implementation details, not a locking guarantee.

use crate::session::SessionRuntime;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, Weak};

tokio::task_local! {
    static OWNER: (usize, Arc<tokio::sync::OwnedRwLockWriteGuard<()>>);
    static READ_OWNER: (usize, Arc<tokio::sync::OwnedRwLockReadGuard<()>>);
    static REQUEST: usize;
    static TERMINAL_READER: (usize, String);
    static TERMINAL_WRITER: (usize, String);
}

/// A held terminal read. Tokio's `RwLock` is fair, so a nested read would deadlock
/// behind a pending writer; nested work runs in [`TerminalReadGuard::scope`] instead.
pub(crate) struct TerminalReadGuard {
    owner: usize,
    name: String,
    _guard: tokio::sync::OwnedRwLockReadGuard<()>,
}

impl TerminalReadGuard {
    pub(crate) async fn scope<F: Future>(&self, operation: F) -> F::Output {
        TERMINAL_READER
            .scope((self.owner, self.name.clone()), operation)
            .await
    }
}

/// A synchronous task-file owner inherits the active request's session guard.
/// It performs no manager callbacks while holding these leases.
pub(super) fn task_io_guards() -> impl Send + 'static {
    (
        OWNER.try_with(|(_, guard)| guard.clone()).ok(),
        READ_OWNER.try_with(|(_, guard)| guard.clone()).ok(),
    )
}

/// Capture before spawning: a request already reloaded and authorized against
/// accepted state must not trigger another disk reload inside its owned work.
fn carry_request_context<F: Future>(owner: usize, operation: F) -> impl Future<Output = F::Output> {
    let active = REQUEST
        .try_with(|current| *current == owner)
        .unwrap_or(false);
    async move {
        if active {
            REQUEST.scope(owner, operation).await
        } else {
            operation.await
        }
    }
}

/// Attribute a wait for the global session boundary to the current HTTP request, if any.
async fn lock_wait<F: Future>(acquire: F) -> F::Output {
    crate::request_timing::measure(crate::request_timing::Phase::Lock, acquire).await
}

/// Exclusive holds longer than this stall every scoped request, and shared ones do as soon
/// as an exclusive caller queues; log both with their owner.
const LONG_HOLD: std::time::Duration = std::time::Duration::from_millis(500);

/// Name the owner of a long hold. Nested callers that inherited the guard, owned ones
/// included, are not reported; the outermost acquisition covers them. A hold includes time
/// the owner spent waiting on other locks or I/O, which is usually the reason it is long.
/// Every API request enters through the same admission wrapper, so `owner` alone does not
/// say which one held the boundary; `request` names its route.
fn report_long_hold(held: std::time::Instant, shared: bool, owner: impl std::fmt::Display) {
    let elapsed = held.elapsed();
    if elapsed >= LONG_HOLD {
        let request = crate::request_timing::current_request();
        tracing::info!(
            target: "slopd::boundary",
            held_ms = crate::clock::duration_us(elapsed) / 1000,
            %owner,
            request = request.as_deref(),
            shared,
            "long session hold"
        );
    }
}

/// Reuse live per-name locks and discard expired names as temporary terminals disappear.
fn named_lock<T: Default>(locks: &Mutex<HashMap<String, Weak<T>>>, name: &str) -> Arc<T> {
    let mut locks = locks.lock().unwrap_or_else(|error| error.into_inner());
    if let Some(lock) = locks.get(name).and_then(Weak::upgrade) {
        return lock;
    }
    locks.retain(|_, lock| lock.strong_count() > 0);
    let lock = Arc::new(T::default());
    locks.insert(name.to_string(), Arc::downgrade(&lock));
    lock
}

impl SessionRuntime {
    /// Lifecycle callers already hold the session boundary. Acquire this guard before
    /// tmux identity changes, and keep it through live-state publication or rollback.
    /// Root terminal input uses only this boundary; scoped admission retains the global
    /// authorization boundary. Queued delivery rechecks identity under this guard.
    pub(crate) fn terminal_boundary(&self, name: &str) -> Arc<tokio::sync::RwLock<()>> {
        named_lock(&self.terminal_boundaries, name)
    }

    pub(crate) async fn terminal_read(&self, name: &str) -> TerminalReadGuard {
        TerminalReadGuard {
            owner: self as *const Self as usize,
            name: name.to_owned(),
            _guard: self.terminal_boundary(name).read_owned().await,
        }
    }

    pub(super) fn terminal_read_held(&self, name: &str) -> bool {
        TERMINAL_READER
            .try_with(|(owner, held)| *owner == self as *const Self as usize && held == name)
            .unwrap_or(false)
    }

    /// Run `operation` as the owner of this name's terminal writer, which the caller holds.
    /// Nested work that would take the terminal read checks [`Self::terminal_write_held`].
    pub(super) async fn with_terminal_writer<F: Future>(
        &self,
        name: &str,
        _writer: &tokio::sync::OwnedRwLockWriteGuard<()>,
        operation: F,
    ) -> F::Output {
        TERMINAL_WRITER
            .scope((self as *const Self as usize, name.to_owned()), operation)
            .await
    }

    pub(super) fn terminal_write_held(&self, name: &str) -> bool {
        TERMINAL_WRITER
            .try_with(|(owner, held)| *owner == self as *const Self as usize && held == name)
            .unwrap_or(false)
    }

    /// Resize publication and redraw restoration serialize only within this name.
    pub(super) fn terminal_resize(&self, name: &str) -> Arc<tokio::sync::Mutex<()>> {
        named_lock(&self.terminal_resizes, name)
    }

    pub(super) fn session_write_operation_active(&self) -> bool {
        OWNER
            .try_with(|current| current.0 == self as *const Self as usize)
            .unwrap_or(false)
    }

    /// A shared operation cannot upgrade; optional exclusive work checks this first.
    pub(crate) fn session_read_operation_active(&self) -> bool {
        !self.session_write_operation_active()
            && READ_OWNER
                .try_with(|current| current.0 == self as *const Self as usize)
                .unwrap_or(false)
    }

    pub(crate) fn session_request_active(&self) -> bool {
        REQUEST
            .try_with(|owner| *owner == self as *const Self as usize)
            .unwrap_or(false)
    }

    /// Mark an admitted request so nested operations preserve its accepted configuration.
    /// Application reloads before entering this scope and retains the appropriate guard.
    pub(crate) async fn admitted_request<F: Future>(&self, request: F) -> F::Output {
        REQUEST.scope(self as *const Self as usize, request).await
    }

    pub(crate) async fn session_read_operation<'a, F: Future + 'a>(
        &'a self,
        operation: F,
    ) -> F::Output {
        let owner = self as *const Self as usize;
        if OWNER
            .try_with(|current| current.0 == owner)
            .unwrap_or(false)
            || READ_OWNER
                .try_with(|current| current.0 == owner)
                .unwrap_or(false)
        {
            return operation.await;
        }
        let guard = Arc::new(lock_wait(self.session_boundary.clone().read_owned()).await);
        let held = std::time::Instant::now();
        let output = READ_OWNER.scope((owner, guard), operation).await;
        report_long_hold(held, true, std::any::type_name::<F>());
        output
    }

    /// Keep a shared operation and its resource guards alive across requester
    /// cancellation. Nested exclusive callers retain their stronger boundary.
    #[expect(
        clippy::expect_used,
        reason = "propagate a panic from the owned operation"
    )]
    pub(crate) async fn owned_session_read_operation<F>(self: &Arc<Self>, operation: F) -> F::Output
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        if self.session_write_operation_active() {
            return self.owned_session_operation(operation).await;
        }
        let owner = Arc::as_ptr(self) as usize;
        let inherited = READ_OWNER
            .try_with(|current| (current.0 == owner).then(|| current.1.clone()))
            .ok()
            .flatten();
        let fresh = inherited.is_none();
        let guard = match inherited {
            Some(guard) => guard,
            None => Arc::new(lock_wait(self.session_boundary.clone().read_owned()).await),
        };
        let held = std::time::Instant::now();
        let output =
            tokio::spawn(READ_OWNER.scope((owner, guard), carry_request_context(owner, operation)))
                .await
                .expect("owned shared operation panicked");
        if fresh {
            report_long_hold(held, true, std::any::type_name::<F>());
        }
        output
    }

    /// Transfer a prepared operation and its exclusive guard to an owned task.
    /// Nested callers share the guard, so cancellation cannot release identity
    /// protection before resource commit or cleanup finishes.
    #[expect(
        clippy::expect_used,
        reason = "propagate a panic from the owned operation rather than treating a partial transaction as successful"
    )]
    pub(crate) async fn owned_session_operation<F>(self: &Arc<Self>, operation: F) -> F::Output
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let owner = Arc::as_ptr(self) as usize;
        let inherited = OWNER
            .try_with(|current| (current.0 == owner).then(|| current.1.clone()))
            .ok()
            .flatten();
        let fresh = inherited.is_none();
        let guard = match inherited {
            Some(guard) => guard,
            None => {
                assert!(
                    !READ_OWNER
                        .try_with(|current| current.0 == owner)
                        .unwrap_or(false),
                    "exclusive session operation inside a shared boundary"
                );
                Arc::new(lock_wait(self.session_boundary.clone().write_owned()).await)
            }
        };
        let held = std::time::Instant::now();
        let output =
            tokio::spawn(OWNER.scope((owner, guard), carry_request_context(owner, operation)))
                .await
                .expect("owned session operation panicked");
        if fresh {
            report_long_hold(held, false, std::any::type_name::<F>());
        }
        output
    }

    /// Owned work whose stages take the boundary themselves. A caller already holding it
    /// lends it to every stage instead, since a nested acquisition would deadlock.
    #[expect(
        clippy::expect_used,
        reason = "propagate a panic from the owned operation"
    )]
    pub(crate) async fn owned_staged_operation<F>(self: &Arc<Self>, operation: F) -> F::Output
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let owner = Arc::as_ptr(self) as usize;
        if self.session_write_operation_active()
            || READ_OWNER
                .try_with(|current| current.0 == owner)
                .unwrap_or(false)
        {
            return self.owned_session_read_operation(operation).await;
        }
        tokio::spawn(operation)
            .await
            .expect("owned staged operation panicked")
    }

    /// Nested lifecycle calls share the boundary. Spawned tasks must acquire their own boundary.
    /// Panics inside a shared operation of this runtime, which would deadlock.
    #[track_caller]
    pub(crate) fn session_operation<'a, F: Future + 'a>(
        &'a self,
        operation: F,
    ) -> impl Future<Output = F::Output> + 'a {
        let operation = Box::pin(operation);
        let caller = std::panic::Location::caller();
        async move {
            let owner = self as *const Self as usize;
            if OWNER
                .try_with(|current| current.0 == owner)
                .unwrap_or(false)
            {
                return operation.await;
            }
            assert!(
                !READ_OWNER
                    .try_with(|current| current.0 == owner)
                    .unwrap_or(false),
                "exclusive session operation inside a shared boundary"
            );
            let guard = Arc::new(lock_wait(self.session_boundary.clone().write_owned()).await);
            let held = std::time::Instant::now();
            let output = OWNER.scope((owner, guard), operation).await;
            report_long_hold(held, false, caller);
            output
        }
    }
}

#[cfg(test)]
#[path = "boundary_tests.rs"]
mod tests;
