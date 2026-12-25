//! The flow engine (SW-690 M2): evaluation, replay, the run store, checks and flow tests.
//!
//! - `evaluate`: the pure step function. One evaluation runs a flow from the top against a
//!   [`CallHandler`](super::api::call::CallHandler) and stops at the first call the handler
//!   cannot answer, at the end of `main`, or at an error.
//! - `replay`: the handler that answers from a run's journal.
//! - `runs`: typed access to the run tables of `flows.sqlite3` (`flows::store` owns the schema).
//! - `capacity`: a flow's worker limits: the reservations each spawn holds and every decision
//!   over them, serialized per flow.
//! - `check`: the save-time pipeline (syntax, lint, types, workspace checks, tests).
//! - `testing`: `NAME_test.star` files run against scripted call results.
//! - `isolate`: every evaluation of flow text the daemon asks for runs in a `slopd flows-eval`
//!   child under memory, CPU and wall-clock limits; the modules above are what the child runs.
//!
//! - `service`: the engine loop: lanes that step runs one at a time each, the tick, shutdown.
//!   `step` moves one run; `starts` admits new runs (route, triggers, child runs);
//!   `triggers` dispatches events and schedules; `actions` applies cancel, retry, skip and
//!   reassign; `dry` makes a stored-nothing dry run; `meta` keeps a run's event and wall time;
//!   `views` reads runs for the routes; `locks` are the per-flow and per-run async locks.
//! - `host`: what the loop needs from the daemon (flow store, decisions, outboxes, clock);
//!   `daemon` implements it and registers the engine.
//!
//! The executor (`flows::exec`, M3) owns what each call does.

pub(crate) mod actions;
pub(crate) mod capacity;
pub(crate) mod check;
pub(crate) mod daemon;
pub(crate) mod dry;
pub(crate) mod evaluate;
pub(crate) mod host;
pub(crate) mod isolate;
mod locks;
pub(crate) mod meta;
pub(crate) mod replay;
pub(crate) mod runs;
pub(crate) mod service;
pub(crate) mod starts;
pub(crate) mod step;
pub(crate) mod testing;
pub(crate) mod triggers;
pub(crate) mod views;

#[cfg(test)]
pub(crate) mod fixtures;
#[cfg(test)]
pub(crate) mod harness;

/// Journal entries one run may record; the next call fails the run.
pub(crate) const MAX_JOURNAL: usize = 1000;

/// Operations one evaluation may spend: statements (the evaluator's statement hook), loop
/// iterations and calls (starlark's ticks) and `range()` items. Replaying a 500-call Deliver run
/// spends about 3 000; the limit stops loops and comprehensions that make no API calls.
pub(crate) const MAX_OPERATIONS: u64 = 1_000_000;

/// How deep a value crossing the API may nest (lists and dicts): call arguments, `main`'s
/// result, recorded outcomes and run inputs. Deeper values are refused where they are made, so
/// every value fits serde_json's decoding limit (128) inside a `flows-eval` reply.
pub(crate) const MAX_VALUE_DEPTH: usize = 64;

/// Serialized size of one call's arguments, one recorded outcome and `main`'s result. Refused
/// where they are made (a Starlark error at the call), so a journal grows by at most this much
/// per call.
pub(crate) const MAX_VALUE_BYTES: usize = 1 << 20;

/// Serialized size of one `flows-eval` request (a step's sources, inputs and whole journal).
/// A larger one fails the run: it would only grow.
pub(crate) const MAX_REQUEST_BYTES: usize = 32 << 20;

/// `test_*` functions one flow test file may have.
pub(crate) const MAX_TESTS: usize = 100;

/// Wall-clock bound of a check's tests, inside their child: the tests stop with a message per
/// test before the parent kills the child (`isolate::EVAL_DEADLINE`). Memory and the cost of
/// one builtin call are bounded by the child's limits, not here.
pub(crate) const CHECK_TEST_DEADLINE: std::time::Duration =
    crate::clock::budget(std::time::Duration::from_secs(8));

/// Longest chain of runs started by events other runs caused.
pub(crate) const MAX_CHAIN_DEPTH: u32 = 5;

/// Default wall time of a run (`limits(wall_time=)` overrides it).
pub(crate) const DEFAULT_WALL_TIME: &str = "7d";

/// Default cap on live runs per flow (`limits(live_runs=)` overrides it).
pub(crate) const DEFAULT_LIVE_RUNS: u32 = 20;

/// Default cap on starts per flow per minute (`limits(runs_per_minute=)` overrides it).
pub(crate) const DEFAULT_RUNS_PER_MINUTE: u32 = 60;
