//! The typed Starlark surface of flows (SW-690): globals, namespaces and value types.
//!
//! Contract owned by the flows integration branch: the engine (`flows::engine`), the check
//! pipeline, flow tests and the executor build against these names and shapes. Every
//! workspace-touching function goes through `call::invoke*`; declarations are pure.

pub(crate) mod call;
pub(crate) mod decl;
pub(crate) mod modules;
pub(crate) mod values;

use starlark::environment::{Globals, GlobalsBuilder, LibraryExtension};
use starlark::syntax::{Dialect, DialectTypes};

/// Flows' dialect: Starlark with type annotations; no `load` across projects (checked when the
/// loader resolves paths), no f-strings yet.
pub(crate) fn dialect() -> Dialect {
    Dialect {
        enable_types: DialectTypes::Enable,
        enable_f_strings: false,
        ..Dialect::Extended
    }
}

/// The globals every flow sees.
pub(crate) fn globals() -> Globals {
    builder().build()
}

/// The flow globals, open for flow tests to add their own.
pub(crate) fn builder() -> GlobalsBuilder {
    GlobalsBuilder::extended_by(&[
        LibraryExtension::StructType,
        LibraryExtension::Json,
        LibraryExtension::Typing,
        LibraryExtension::Print,
    ])
    .with(modules::core)
    .with_namespace("param", modules::param_module)
    .with_namespace("card", modules::card_module)
    .with_namespace("task", modules::task_module)
    .with_namespace("worker", modules::worker_module)
    .with_namespace("flows", modules::flow_module)
    .with_namespace("agent", modules::agent_module)
    .with_namespace("worktree", modules::worktree_module)
    .with_namespace("checks", modules::checks_module)
    .with_namespace("ask", modules::ask_module)
    .with_namespace("notify", modules::notify_module)
    .with_namespace("host", modules::host_module)
}

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;
