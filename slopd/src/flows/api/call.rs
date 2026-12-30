//! The one door between a flow's Starlark evaluation and the outside world.
//!
//! Every API function builds a [`Call`] and hands it to [`invoke`]. The evaluation's
//! [`FlowContext`] (in `Evaluator::extra`) owns a [`CallHandler`]: the engine's replay
//! (`flows::engine`) answers from the run's journal, flow tests answer from a script. A call the
//! handler cannot answer yet suspends evaluation: [`invoke`] records it as the pending call and
//! returns an error that Starlark cannot catch (it has no `try`), so the step function reads the
//! pending call from the context, never from error text.

use std::cell::RefCell;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use starlark::any::ProvidesStaticType;
use starlark::eval::Evaluator;
use starlark::values::Value;
use starlark::values::none::NoneOr;

use super::decl::FlowDecl;
use super::values::from_json;

/// One API call as the journal records it. `name` is the dotted Starlark name (`card.update`,
/// `wt.rebase`, `wait_all`); `args` is a JSON object of the call's arguments, typed values
/// encoded as references (see `values::Reference`). Replay compares both for equality.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Call {
    pub(crate) name: String,
    pub(crate) args: Json,
}

/// The one `on_timeout=` a wait takes: its timeout is a result, not an error.
pub(crate) const RETURN: &str = "return";

impl Call {
    /// How long the call may wait, as the script gave it (`deadline` for `ask.host`).
    pub(crate) fn timeout(&self) -> Option<&str> {
        ["timeout", "deadline"]
            .iter()
            .find_map(|key| self.args.get(*key).and_then(Json::as_str))
    }

    /// Whether the call returns what it waited for, still open, when its timeout passes.
    pub(crate) fn returns_on_timeout(&self) -> bool {
        self.args.get("on_timeout").and_then(Json::as_str) == Some(RETURN)
    }
}

/// What a wait that ran out of time says: raised, or the `error` of the value it returns.
pub(crate) fn timeout_error(duration: &str) -> String {
    format!("timeout after {duration}")
}

/// A wait's arguments with its `on_timeout`, recorded only when the script gives it: replay
/// compares arguments, and a run from before the option has none in its journal.
pub(super) fn with_on_timeout(mut args: Json, on_timeout: NoneOr<&str>) -> starlark::Result<Json> {
    if let Some(choice) = on_timeout.into_option() {
        if choice != RETURN {
            return Err(starlark::Error::new_other(anyhow::anyhow!(
                "on_timeout must be \"{RETURN}\", not {choice:?}; without it a timeout fails the run"
            )));
        }
        if let Some(args) = args.as_object_mut() {
            args.insert("on_timeout".to_owned(), Json::from(choice));
        }
    }
    Ok(args)
}

/// What a handler knows about a call: its recorded result, its recorded error (raised again in
/// the script), or nothing yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Answer {
    Value(Json),
    Error(String),
    Pending,
    /// The call does not match the recorded call at this position: the run fails.
    Diverged(String),
}

/// Answers calls during one evaluation. Implemented by the engine (journal replay) and the flow
/// test runner (scripted results). `answer` runs on the evaluating thread and must not block.
pub(crate) trait CallHandler {
    fn answer(&self, call: &Call) -> Answer;
}

/// Why an evaluation stopped early, read by the step function after `eval_function` returns.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Interrupt {
    /// The first call the handler could not answer; the engine executes it next.
    Suspended(Call),
    /// The handler refused the call: the script no longer matches its journal.
    Diverged(String),
}

/// The per-evaluation context placed in `Evaluator::extra`.
#[derive(ProvidesStaticType)]
pub(crate) struct FlowContext<'a> {
    pub(crate) handler: &'a dyn CallHandler,
    /// Set by `flow(...)` when the module's top level runs.
    pub(crate) declaration: RefCell<Option<FlowDecl>>,
    pub(crate) interrupt: RefCell<Option<Interrupt>>,
    /// `print` output of this evaluation; the engine keeps only lines after the replayed prefix.
    pub(crate) log: RefCell<Vec<String>>,
}

impl<'a> FlowContext<'a> {
    pub(crate) fn new(handler: &'a dyn CallHandler) -> Self {
        Self {
            handler,
            declaration: RefCell::new(None),
            interrupt: RefCell::new(None),
            log: RefCell::new(Vec::new()),
        }
    }
}

/// Marker text of the suspending error. Never parsed: the context says why evaluation stopped.
pub(crate) const SUSPEND: &str = "flow suspended at an unrecorded call";

pub(crate) fn context<'e>(eval: &'e Evaluator) -> anyhow::Result<&'e FlowContext<'e>> {
    eval.extra
        .and_then(|extra| extra.downcast_ref::<FlowContext>())
        .ok_or_else(|| anyhow::anyhow!("flow API called outside a flow evaluation"))
}

/// Journals one call and returns its result as an untyped Starlark value.
pub(crate) fn invoke<'v>(
    eval: &mut Evaluator<'v, '_, '_>,
    name: &str,
    args: Json,
) -> starlark::Result<Value<'v>> {
    let json = answer(eval, name, args)?;
    Ok(from_json(eval.heap(), &json))
}

/// Journals one call whose result has a known type.
pub(crate) fn invoke_as<T: DeserializeOwned>(
    eval: &mut Evaluator,
    name: &str,
    args: Json,
) -> starlark::Result<T> {
    let json = answer(eval, name, args)?;
    serde_json::from_value(json).map_err(|error| {
        starlark::Error::new_other(anyhow::anyhow!(
            "{name}: recorded result does not decode: {error}"
        ))
    })
}

/// Journals one call whose result is ignored by the script (recorded anyway).
pub(crate) fn invoke_unit(
    eval: &mut Evaluator,
    name: &str,
    args: Json,
) -> starlark::Result<starlark::values::none::NoneType> {
    answer(eval, name, args)?;
    Ok(starlark::values::none::NoneType)
}

fn answer(eval: &mut Evaluator, name: &str, args: Json) -> starlark::Result<Json> {
    let ctx = context(eval).map_err(starlark::Error::new_other)?;
    if ctx.interrupt.borrow().is_some() {
        // Never reached in practice (the first interrupt unwinds), kept so a second call cannot
        // overwrite the first pending call.
        return Err(starlark::Error::new_other(anyhow::anyhow!(SUSPEND)));
    }
    let call = Call {
        name: name.to_owned(),
        args,
    };
    match ctx.handler.answer(&call) {
        Answer::Value(json) => Ok(json),
        Answer::Error(message) => Err(starlark::Error::new_other(anyhow::anyhow!(
            "{name}: {message}"
        ))),
        Answer::Diverged(message) => {
            *ctx.interrupt.borrow_mut() = Some(Interrupt::Diverged(message.clone()));
            Err(starlark::Error::new_other(anyhow::anyhow!(
                "{name}: {message}"
            )))
        }
        Answer::Pending => {
            *ctx.interrupt.borrow_mut() = Some(Interrupt::Suspended(call));
            Err(starlark::Error::new_other(anyhow::anyhow!(SUSPEND)))
        }
    }
}
