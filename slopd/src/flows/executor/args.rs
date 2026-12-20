//! Decoding a call's argument JSON (built by `api/modules.rs` and `api/values.rs`) into the
//! struct each namespace declares for it. Unknown keys are ignored, missing optional ones
//! default, so a journal written by an older API keeps decoding.
use anyhow::{Context, Result};
use serde::de::DeserializeOwned;

use crate::flows::api::call::Call;

pub(super) fn decode<T: DeserializeOwned>(call: &Call) -> Result<T> {
    serde_json::from_value(call.args.clone())
        .with_context(|| format!("{}: malformed arguments", call.name))
}
