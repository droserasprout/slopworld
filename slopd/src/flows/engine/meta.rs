//! What a run keeps beside its inputs: the trigger event's value, its wall-time deadline and
//! the `limits()` its permissions are narrowed by, all fixed at start. `runs` has no columns for them, so they ride in the stored inputs
//! object under the reserved key [`META_KEY`], which no flow input can take (input names are
//! Starlark identifiers). Evaluation and every view see the inputs without it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

use crate::flows::api::decl::LimitsSpec;

/// The reserved inputs key.
pub(crate) const META_KEY: &str = "$engine";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct RunMeta {
    /// The `event` value of an event-triggered run, read with the run's scope at start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) event: Option<Json>,
    /// When the run fails for its wall time (`limits(wall_time=)`, default 7 days).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) wall_ms: Option<u64>,
    /// The started version's `limits()`: every step's grant is its owner's current
    /// permissions narrowed by these, whatever the flow's file says now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) limits: Option<LimitsSpec>,
}

/// Stored inputs: the flow's inputs plus the meta record.
pub(crate) fn store(mut inputs: Map<String, Json>, meta: &RunMeta) -> Json {
    if let Ok(meta) = serde_json::to_value(meta) {
        inputs.insert(META_KEY.to_owned(), meta);
    }
    Json::Object(inputs)
}

/// Splits stored inputs into the flow's inputs and the meta record. A missing or malformed
/// record is empty (no event, the default wall time from `started_ms` applies elsewhere).
pub(crate) fn split(stored: &Json) -> (Json, RunMeta) {
    let Some(object) = stored.as_object() else {
        return (stored.clone(), RunMeta::default());
    };
    let mut inputs = object.clone();
    let meta = inputs
        .remove(META_KEY)
        .and_then(|meta| serde_json::from_value(meta).ok())
        .unwrap_or_default();
    (Json::Object(inputs), meta)
}
