//! Flow inputs given as dynamic flags after the flow name (`flow start NAME --worktree W`).
//! The flow's declared inputs (`FlowInput`, read from the daemon) decide which flags exist,
//! how values become JSON, and which are required; the daemon still validates the values
//! themselves (that a worktree or agent exists). `flow` owns the requests around this.

use crate::shared::wire::FlowInput;
use serde_json::{Map, Value};

/// `"attached"` on an agent input: the UI prefills attached agents, the CLI the caller.
const ATTACHED: &str = "\"attached\"";

/// Flags as typed, in order: name (hyphens read as underscores) and value. A flag with no
/// value is `None`, which only a `bool` input accepts (as `true`).
pub(super) fn parse_flags(words: &[String]) -> Result<Vec<(String, Option<String>)>, String> {
    let mut flags: Vec<(String, Option<String>)> = Vec::new();
    let mut words = words.iter().peekable();
    while let Some(word) = words.next() {
        let Some(flag) = word.strip_prefix("--").filter(|flag| !flag.is_empty()) else {
            return Err(format!(
                "Expected an input flag such as --worktree, got `{word}`. Inputs are --INPUT VALUE pairs after the flow name."
            ));
        };
        let (name, value) = match flag.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => match words.next_if(|next| !next.starts_with("--")) {
                Some(value) => (flag, Some(value.clone())),
                None => (flag, None),
            },
        };
        let name = name.replace('-', "_");
        if flags.iter().any(|(seen, _)| *seen == name) {
            return Err(format!("Input --{name} is given twice."));
        }
        flags.push((name, value));
    }
    Ok(flags)
}

/// How missing inputs are treated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Required {
    /// A start: every input without a default must be given.
    All,
    /// A dry run against a recorded event, whose flow may take its inputs from the event.
    None,
}

/// The `inputs_json` object for `flags` against the flow's declared inputs. Unknown inputs
/// are refused here, before anything reaches the daemon; `caller` fills an agent input that
/// defaults to `"attached"` when the caller is an agent (`None` for the user).
pub(super) fn inputs_json(
    flow: &str,
    declared: &[FlowInput],
    flags: Vec<(String, Option<String>)>,
    caller: Option<&str>,
    required: Required,
) -> Result<String, String> {
    let mut inputs = Map::new();
    for (name, value) in flags {
        let Some(input) = declared.iter().find(|input| input.name == name) else {
            return Err(unknown(flow, &name, declared));
        };
        inputs.insert(name, value_of(input, value)?);
    }
    for input in declared {
        if inputs.contains_key(&input.name) {
            continue;
        }
        match (&input.default_json, caller) {
            (Some(default), Some(caller)) if input.kind == "agent" && default == ATTACHED => {
                inputs.insert(input.name.clone(), Value::String(caller.to_owned()));
            }
            (Some(_), _) => {}
            (None, _) if required == Required::None => {}
            (None, _) => {
                return Err(format!(
                    "Flow {flow} needs --{} ({}).",
                    input.name,
                    describe_kind(input)
                ));
            }
        }
    }
    serde_json::to_string(&Value::Object(inputs)).map_err(|error| error.to_string())
}

fn unknown(flow: &str, name: &str, declared: &[FlowInput]) -> String {
    let known = if declared.is_empty() {
        "it declares no inputs".to_owned()
    } else {
        format!(
            "it declares {}",
            declared
                .iter()
                .map(|input| format!("--{}", input.name))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!(
        "Flow {flow} has no input --{name}; {known}. Options such as --project, --event and --json go before the flow name."
    )
}

/// A raw value as the daemon expects it: numbers and booleans as JSON scalars, everything
/// else (worktree ID or name, agent name, card key, text) as a string.
fn value_of(input: &FlowInput, value: Option<String>) -> Result<Value, String> {
    let name = &input.name;
    let Some(value) = value else {
        return if input.kind == "bool" {
            Ok(Value::Bool(true))
        } else {
            Err(format!(
                "Input --{name} needs a value ({}).",
                describe_kind(input)
            ))
        };
    };
    match input.kind.as_str() {
        "int" => value
            .parse::<i64>()
            .map(Value::from)
            .map_err(|_error| format!("Input --{name} takes a whole number, not `{value}`.")),
        "bool" => match value.as_str() {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(format!(
                "Input --{name} takes true or false, not `{value}`."
            )),
        },
        "choice" if !input.choices.contains(&value) => Err(format!(
            "Input --{name} takes one of {}, not `{value}`.",
            input.choices.join(", ")
        )),
        _ => Ok(Value::String(value)),
    }
}

/// `worktree`, `choice: a, b`.
pub(super) fn describe_kind(input: &FlowInput) -> String {
    if input.kind == "choice" && !input.choices.is_empty() {
        format!("choice: {}", input.choices.join(", "))
    } else {
        input.kind.clone()
    }
}

/// `required`, `default: you (the calling agent)`, `default: 3`.
pub(super) fn describe_default(input: &FlowInput) -> String {
    match input.default_json.as_deref() {
        None => "required".to_owned(),
        Some(ATTACHED) if input.kind == "agent" => {
            "default: the calling agent, else the worktree's attached agent".to_owned()
        }
        Some(json) => format!("default: {json}"),
    }
}

#[cfg(test)]
#[path = "flow_inputs_tests.rs"]
mod tests;
