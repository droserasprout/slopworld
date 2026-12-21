//! Flows (SW-690): durable Starlark automations over the board, tasks, workers and Git.
//!
//! - `api`: the typed Starlark surface every flow, check and test is evaluated against.
//! - `events`: typed workspace events each store appends to its outbox.
//! - `store`: `flows.sqlite3` (sources, runs, journals, waits, decisions, positions).
//! - `engine`: the step function, journal replay, run store access, checks and flow tests.
//! - `exec`: the engine/executor boundary: what one call does and how a wait is re-checked.
//! - `decisions`: the Inbox's decisions (ask, answer, withdraw, expire, thread folding).
//! - `diagram`: the generated diagram of a flow source (nodes and edges from its AST).
//! - `filter`: whether a workspace event matches an event trigger.
//! - `executor`: the daemon effects behind every API call (`DaemonExecutor`, SW-693).
//! - `templates`: built-in flows (Deliver) that projects copy.
//!
//! Contracts live here; the engine, the executor, the Inbox and the API handlers build on them.

// Contracts land before their consumers; each wave removes this as it wires them in (M7 at latest).
#![allow(
    dead_code,
    reason = "contracts land before the engine, executor and handlers that use them"
)]

pub(crate) mod api;
pub(crate) mod decisions;
pub(crate) mod diagram;
pub(crate) mod engine;
pub(crate) mod events;
pub(crate) mod exec;
pub(crate) mod executor;
pub(crate) mod filter;
pub(crate) mod store;
pub(crate) mod templates;
