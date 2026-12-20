//! What a flow declares at its top level: `flow(...)` with triggers, typed inputs, key and
//! limits. Declarations run once per evaluation and are pure (no journal), so the check
//! pipeline, the engine and the UI read the same [`FlowDecl`] from any evaluation of the module.

use std::collections::BTreeMap;
use std::fmt;

use allocative::Allocative;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use starlark::any::ProvidesStaticType;
use starlark::starlark_simple_value;
use starlark::values::{NoSerialize, StarlarkValue, starlark_value};

/// The name under which `flow(main=...)` stores the entry function in the module.
pub(crate) const MAIN: &str = "__flow_main__";

/// A flow's declaration. `main`'s parameters are the input names, plus `event` for event and
/// schedule triggers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct FlowDecl {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) triggers: Vec<TriggerSpec>,
    /// Declaration order is the start dialog's order.
    pub(crate) inputs: Vec<(String, ParamSpec)>,
    /// An input name; at most one live run per value of that input.
    pub(crate) key: Option<String>,
    pub(crate) limits: LimitsSpec,
    /// React to events this flow's own runs caused (off by default).
    pub(crate) self_trigger: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum TriggerSpec {
    /// Explicit start from the UI, the CLI, or `flows.start`.
    Start,
    /// Timers' schedule syntax: `at` a calendar (`Mon..Fri 09:00`) or `every` an interval.
    Schedule {
        at: Option<String>,
        every: Option<String>,
        timezone: Option<String>,
    },
    /// A workspace event (`flows::events::EventKind::name`, e.g. `card.moved`) whose payload
    /// matches every filter (`to`, `column`, `status`, `label`, `passed`, ...).
    Event {
        kind: String,
        filter: BTreeMap<String, Json>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ParamKind {
    Worktree,
    Agent,
    Card,
    Str,
    Int,
    Bool,
    Choice,
}

/// One typed input. Inputs are resolved to typed values (a `Worktree`, an `Agent`) when a run
/// starts and stored resolved, so replay sees the same values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ParamSpec {
    pub(crate) kind: ParamKind,
    pub(crate) description: String,
    /// `None` means required. `param.agent(default="attached")`: the UI prefills the worktree's
    /// attached agents, the CLI the calling agent.
    pub(crate) default: Option<Json>,
    /// For `param.choice`.
    pub(crate) choices: Vec<String>,
}

/// Limits that narrow the owner's permissions and bound cost (`limits(...)`). Unset fields take
/// the engine defaults (`flows::engine::DEFAULT_LIMITS`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct LimitsSpec {
    pub(crate) workers_per_day: Option<u32>,
    pub(crate) live_workers: Option<u32>,
    pub(crate) runs_per_minute: Option<u32>,
    pub(crate) live_runs: Option<u32>,
    /// A duration (`"24h"`).
    pub(crate) wall_time: Option<String>,
    /// Commands `host.run` may use; must be within the owner's `host_commands` permission.
    pub(crate) host_commands: Vec<String>,
    /// `off`, `read`, `write`: board access, narrowing the owner's.
    pub(crate) board: Option<String>,
}

// ── Starlark values for declaration arguments ──────────────────────────

macro_rules! decl_value {
    ($name:ident($inner:ty), $type_name:literal) => {
        #[derive(Clone, Debug, ProvidesStaticType, Allocative, NoSerialize)]
        pub(crate) struct $name(#[allocative(skip)] pub(crate) $inner);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "<{}>", $type_name)
            }
        }

        starlark_simple_value!($name);

        #[starlark_value(type = $type_name)]
        impl<'v> StarlarkValue<'v> for $name {
            fn attr_ty(_attribute: &str) -> Option<starlark::typing::Ty> {
                None
            }
        }
    };
}

decl_value!(Trigger(TriggerSpec), "Trigger");
decl_value!(Param(ParamSpec), "Param");
decl_value!(Limits(LimitsSpec), "Limits");

/// Builds an event trigger from named filters, dropping unset ones.
pub(crate) fn event_trigger(kind: &str, filters: &[(&str, Option<Json>)]) -> Trigger {
    let filter = filters
        .iter()
        .filter_map(|(key, value)| value.clone().map(|value| ((*key).to_owned(), value)))
        .collect();
    Trigger(TriggerSpec::Event {
        kind: kind.to_owned(),
        filter,
    })
}

/// The JSON filter value of an optional string argument.
pub(crate) fn opt(value: Option<&str>) -> Option<Json> {
    value.map(|value| Json::String(value.to_owned()))
}
