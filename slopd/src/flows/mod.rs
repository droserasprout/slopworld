//! Flows (SW-690): durable Starlark automations over the board, tasks, workers and Git.
//!
//! - `api`: the typed Starlark surface every flow, check and test is evaluated against.
//! - `library`: the flow files of each project and their kept versions (the flow store's disk
//!   side; `application::flows` coordinates it with settings and policy).
//! - `access`: who may read and change flows, and what a save or a settings change does to
//!   mode, owner and approval.
//! - `workspace`: the live workspace checks of the check pipeline.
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

pub(crate) mod access;
pub(crate) mod api;
pub(crate) mod decisions;
pub(crate) mod diagram;
pub(crate) mod engine;
pub(crate) mod events;
pub(crate) mod exec;
pub(crate) mod executor;
pub(crate) mod filter;
pub(crate) mod library;
pub(crate) mod store;
pub(crate) mod templates;
pub(crate) mod workspace;
