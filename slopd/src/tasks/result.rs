//! Structured task results (SW-693): the fields a sender declares (`--result NAME=KIND`,
//! a flow's `result={...}`) and the values a recipient's finish supplies
//! (`--field NAME=VALUE`). Owns parsing and checking only; `service.rs` stores both on the
//! task and refuses a finish that does not match its declaration.
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Most fields one task may declare; a finish carries at most as many values.
pub(crate) const MAX_FIELDS: usize = 32;
/// Longest text value, in bytes. Results are summaries; logs belong in the note.
pub(crate) const MAX_TEXT: usize = 16 * 1024;

/// What a declared field holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FieldKind {
    Text,
    Int,
    Bool,
    /// One of the field's `choices`.
    Choice,
}

impl FieldKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Int => "int",
            Self::Bool => "bool",
            Self::Choice => "choice",
        }
    }

    pub(crate) fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "text" => Self::Text,
            "int" => Self::Int,
            "bool" => Self::Bool,
            "choice" => Self::Choice,
            other => bail!("unknown result kind {other:?}: use text, int, bool or choice"),
        })
    }
}

/// One declared result field.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ResultField {
    pub(crate) name: String,
    pub(crate) kind: FieldKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) choices: Vec<String>,
}

/// A finished field's value. Untagged in the record: TOML and JSON keep the native type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum FieldValue {
    Bool(bool),
    Int(i64),
    Text(String),
}

impl FieldValue {
    pub(crate) fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Bool(value) => serde_json::Value::Bool(*value),
            Self::Int(value) => serde_json::Value::from(*value),
            Self::Text(value) => serde_json::Value::String(value.clone()),
        }
    }
}

/// Finished values by field name.
pub(crate) type Fields = BTreeMap<String, FieldValue>;

/// The fields as one JSON object, as `Task.fields_json` and flows read them.
pub(crate) fn fields_json(fields: &Fields) -> serde_json::Value {
    serde_json::Value::Object(
        fields
            .iter()
            .map(|(name, value)| (name.clone(), value.to_json()))
            .collect(),
    )
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        "invalid result field name {name:?}: use letters, digits, `_` and `-`"
    );
    Ok(())
}

/// Checks a declaration: valid unique names, known kinds, choices only (at least two
/// distinct ones, without surrounding whitespace) for a choice.
pub(crate) fn validate_declaration(fields: &[ResultField]) -> Result<()> {
    ensure!(
        fields.len() <= MAX_FIELDS,
        "a task declares at most {MAX_FIELDS} result fields"
    );
    let mut seen = std::collections::BTreeSet::new();
    for field in fields {
        check_name(&field.name)?;
        ensure!(
            seen.insert(field.name.as_str()),
            "result field {} is declared twice",
            field.name
        );
        match field.kind {
            FieldKind::Choice => {
                let distinct: std::collections::BTreeSet<&str> =
                    field.choices.iter().map(String::as_str).collect();
                ensure!(
                    distinct.len() >= 2 && distinct.len() == field.choices.len(),
                    "result field {} needs at least two distinct choices",
                    field.name
                );
                // A finish trims the submitted value before matching, so a choice with
                // surrounding whitespace could never be selected.
                ensure!(
                    field.choices.iter().all(|choice| !choice.trim().is_empty()
                        && choice.trim() == choice
                        && !choice.contains('|')
                        && choice.len() <= 64),
                    "result field {} has an empty or invalid choice (no surrounding spaces)",
                    field.name
                );
            }
            _ => ensure!(
                field.choices.is_empty(),
                "result field {} is {}, not a choice",
                field.name,
                field.kind.name()
            ),
        }
    }
    Ok(())
}

/// Parses one `NAME=KIND` declaration: `text`, `int`, `bool`, or `a|b|c` for a choice, as
/// `slopctl --result` takes it (slopctl sends it parsed; tests build declarations with it).
#[cfg(test)]
pub(crate) fn parse_declaration(spec: &str) -> Result<ResultField> {
    let Some((name, kind)) = spec.split_once('=') else {
        bail!("expected NAME=KIND, got {spec:?}");
    };
    let (name, kind) = (name.trim().to_owned(), kind.trim());
    let field = if kind.contains('|') {
        ResultField {
            name,
            kind: FieldKind::Choice,
            choices: kind.split('|').map(|c| c.trim().to_owned()).collect(),
        }
    } else {
        ResultField {
            name,
            kind: FieldKind::parse(kind)?,
            choices: Vec::new(),
        }
    };
    validate_declaration(std::slice::from_ref(&field))?;
    Ok(field)
}

/// A flow's `result={"verdict": ["approve", "changes"], "notes": "text"}` as declared fields.
pub(crate) fn declaration_from_json(value: &serde_json::Value) -> Result<Vec<ResultField>> {
    let serde_json::Value::Object(map) = value else {
        bail!("result must map field names to kinds");
    };
    let mut fields = Vec::with_capacity(map.len());
    for (name, kind) in map {
        let field = match kind {
            serde_json::Value::String(kind) => ResultField {
                name: name.clone(),
                kind: FieldKind::parse(kind)
                    .map_err(|error| anyhow::anyhow!("result field {name}: {error}"))?,
                choices: Vec::new(),
            },
            serde_json::Value::Array(choices) => ResultField {
                name: name.clone(),
                kind: FieldKind::Choice,
                choices: choices
                    .iter()
                    .map(|choice| {
                        choice.as_str().map(str::to_owned).ok_or_else(|| {
                            anyhow::anyhow!("result field {name}: choices must be strings")
                        })
                    })
                    .collect::<Result<_>>()?,
            },
            _ => bail!("result field {name}: use \"text\", \"int\", \"bool\" or a list of choices"),
        };
        fields.push(field);
    }
    validate_declaration(&fields)?;
    Ok(fields)
}

/// Checks a finish's values (as given, text) against the declaration and parses them.
/// Every declared field is required; an undeclared one, a wrong kind or an unknown
/// choice is refused naming the field. A task without a declaration takes no fields.
pub(crate) fn parse_fields(
    declared: &[ResultField],
    given: &BTreeMap<String, String>,
) -> Result<Fields> {
    if declared.is_empty() {
        ensure!(
            given.is_empty(),
            "this task declares no result fields; finish it without --field"
        );
        return Ok(Fields::new());
    }
    if let Some(extra) = given
        .keys()
        .find(|name| !declared.iter().any(|field| &field.name == *name))
    {
        bail!("result field {extra} is not declared by this task");
    }
    let mut fields = Fields::new();
    for field in declared {
        let Some(raw) = given.get(&field.name) else {
            bail!(
                "result field {} is missing: finish with --field {}=VALUE ({})",
                field.name,
                field.name,
                describe(field)
            );
        };
        let value = match field.kind {
            FieldKind::Text => {
                ensure!(
                    raw.len() <= MAX_TEXT,
                    "result field {} is longer than {MAX_TEXT} bytes",
                    field.name
                );
                FieldValue::Text(raw.clone())
            }
            FieldKind::Int => FieldValue::Int(raw.trim().parse().map_err(|error| {
                anyhow::anyhow!(
                    "result field {} must be an integer, got {raw:?}: {error}",
                    field.name
                )
            })?),
            FieldKind::Bool => FieldValue::Bool(match raw.trim() {
                "true" | "yes" => true,
                "false" | "no" => false,
                _ => bail!(
                    "result field {} must be true or false, got {raw:?}",
                    field.name
                ),
            }),
            FieldKind::Choice => {
                let choice = raw.trim();
                ensure!(
                    field.choices.iter().any(|c| c == choice),
                    "result field {} must be one of {}, got {raw:?}",
                    field.name,
                    field.choices.join(", ")
                );
                FieldValue::Text(choice.to_owned())
            }
        };
        fields.insert(field.name.clone(), value);
    }
    Ok(fields)
}

/// `text`, `int`, `bool` or `a|b|c`, as `--result` takes it.
pub(crate) fn describe(field: &ResultField) -> String {
    match field.kind {
        FieldKind::Choice => field.choices.join("|"),
        kind => kind.name().to_owned(),
    }
}

#[cfg(test)]
#[path = "result_tests.rs"]
mod tests;
