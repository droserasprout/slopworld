//! Test data shared by the engine's tests: the spec's Deliver flow and its flow tests.
//!
//! `DELIVER` lives in the API contract's tests (`api/api_tests.rs`, a private module); it is read
//! from that file's text here so there is one copy. M7 turns Deliver into a shipped template.

use std::sync::LazyLock;

/// The Deliver flow, verbatim from the API contract's tests.
pub(crate) static DELIVER: LazyLock<String> = LazyLock::new(|| {
    let file = include_str!("../api/api_tests.rs");
    let start = "pub(crate) const DELIVER: &str = r#\"";
    let (_, rest) = file.split_once(start).expect("DELIVER in api_tests.rs");
    let (text, _) = rest.split_once("\"#;").expect("DELIVER ends");
    text.to_owned()
});
