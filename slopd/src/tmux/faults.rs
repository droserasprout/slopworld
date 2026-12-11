//! Test-only failure injection for `Tmux`. Production paths ask the `take_*` hooks at
//! the point where tmux would run; tests arm them with the `*_for_test` setters.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Result, bail};
use tokio::sync::{Notify, oneshot};

use super::Tmux;

#[derive(Default)]
struct RenameControls {
    calls: usize,
    fail_call: usize,
    pause: Option<(Arc<Notify>, Arc<Notify>)>,
}

/// Shared by every clone of one `Tmux`, as its other state is.
#[derive(Default)]
pub(super) struct TestFaults {
    rename: Mutex<RenameControls>,
    start_command: AtomicBool,
    kill: AtomicBool,
    list: AtomicBool,
    attach: AtomicBool,
    stalled_attach: Mutex<Option<oneshot::Sender<u32>>>,
    option_query: Mutex<Option<String>>,
}

/// Faults stay usable after a test panicked holding one, so the first failure is the one reported.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|error| error.into_inner())
}

impl TestFaults {
    /// Fails a `show-options` query for the armed option, once.
    pub(super) fn take_option_query(&self, args: &[&str]) -> Result<()> {
        let mut failure = lock(&self.option_query);
        if args.first() == Some(&"show-options")
            && failure
                .as_deref()
                .is_some_and(|option| args.last() == Some(&option))
        {
            failure.take();
            bail!("injected metadata query failure");
        }
        Ok(())
    }

    pub(super) fn take_list(&self) -> Result<()> {
        if self.list.swap(false, Ordering::SeqCst) {
            bail!("injected tmux listing failure");
        }
        Ok(())
    }

    pub(super) fn take_start_command(&self) -> Result<()> {
        if self.start_command.swap(false, Ordering::Relaxed) {
            bail!("injected command launch failure: secret-worker-token");
        }
        Ok(())
    }

    pub(super) fn take_kill(&self) -> Result<()> {
        anyhow::ensure!(
            !self.kill.swap(false, Ordering::SeqCst),
            "injected tmux kill failure"
        );
        Ok(())
    }

    pub(super) fn take_attach(&self) -> Result<()> {
        anyhow::ensure!(
            !self.attach.swap(false, Ordering::SeqCst),
            "injected control attach failure with secret arguments"
        );
        Ok(())
    }

    /// The armed stall, if any: the attach runs a stand-in child and reports its PID here.
    pub(super) fn take_stalled_attach(&self) -> Option<oneshot::Sender<u32>> {
        lock(&self.stalled_attach).take()
    }

    pub(super) fn next_attach_stalls(&self) -> bool {
        lock(&self.stalled_attach).is_some()
    }

    /// Counts rename calls and fails the armed one.
    pub(super) fn before_rename(&self) -> Result<()> {
        let mut controls = lock(&self.rename);
        controls.calls += 1;
        let call = controls.calls;
        if controls.fail_call == call {
            bail!("injected tmux rename failure on call {call}");
        }
        Ok(())
    }

    /// Holds a finished rename until the test releases it.
    pub(super) async fn after_rename(&self) {
        let pause = lock(&self.rename).pause.take();
        if let Some((started, release)) = pause {
            started.notify_one();
            release.notified().await;
        }
    }
}

impl Tmux {
    /// Make the next session listing fail as if tmux could not be run.
    pub(crate) fn fail_next_list_for_test(&self) {
        self.faults.list.store(true, Ordering::SeqCst);
    }

    pub(crate) fn fail_next_option_query_for_test(&self, option: &str) {
        *lock(&self.faults.option_query) = Some(option.to_owned());
    }

    pub(crate) fn fail_next_start_command_for_test(&self) {
        self.faults.start_command.store(true, Ordering::Relaxed);
    }

    pub(crate) fn fail_next_kill_for_test(&self) {
        self.faults.kill.store(true, Ordering::SeqCst);
    }

    pub(crate) fn stall_next_attach_for_test(&self) -> oneshot::Receiver<u32> {
        let (tx, rx) = oneshot::channel();
        *lock(&self.faults.stalled_attach) = Some(tx);
        rx
    }

    pub(crate) fn fail_next_attach_for_test(&self) {
        self.faults.attach.store(true, Ordering::SeqCst);
    }

    pub(crate) fn fail_rename_call_for_test(&self, call: usize) {
        lock(&self.faults.rename).fail_call = call;
    }

    pub(crate) fn pause_after_rename_for_test(&self) -> (Arc<Notify>, Arc<Notify>) {
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        lock(&self.faults.rename).pause = Some((started.clone(), release.clone()));
        (started, release)
    }
}
