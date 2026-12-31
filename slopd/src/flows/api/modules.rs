//! The flow API: Starlark globals and namespaces. Every function that touches the workspace is a
//! journaled call (`call::invoke*`); call names below are the journal's names and the executor's
//! dispatch keys (`flows::engine::execute`). Declarations (`flow`, triggers, `param`, `limits`,
//! `choice`) are pure.
//!
//! Durations are strings (`"30m"`, `"8h"`, `"7d"`) parsed by the executor with Timers'
//! duration parser; a malformed duration is a check-time error.

// Starlark keyword arguments become Rust parameters; the API mirrors Python-style signatures.
#![expect(clippy::too_many_arguments, reason = "Starlark keyword arguments")]

use serde_json::{Value as Json, json};
use starlark::environment::GlobalsBuilder;
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::typing::Ty;
use starlark::values::dict::DictRef;
use starlark::values::list::{ListRef, UnpackList};
use starlark::values::none::{NoneOr, NoneType};
use starlark::values::type_repr::StarlarkTypeRepr;
use starlark::values::{UnpackValue, Value, ValueLike};

use super::call::{context, invoke, invoke_as, invoke_unit, with_on_timeout};
use super::decl::{
    FlowDecl, Limits, LimitsSpec, MAIN, Param, ParamKind, ParamSpec, Trigger, TriggerSpec,
    event_trigger, opt,
};
use super::values::{
    Agent, Answer, Card, CheckResult, Choice, CommandResult, Event, Item, ItemAnswer, LandResult,
    OpResult, RebaseResult, Run, RunOutcome, Task, Worker, Worktree, dict_to_json, to_json,
};

// ── Argument unions ────────────────────────────────────────────────────

/// Declares an argument type accepting a union of typed values (and lists of them); carries the
/// value through and encodes it with references.
macro_rules! union_arg {
    ($name:ident, [$($ty:ty),*], strings: $strings:literal, lists: $lists:literal) => {
        pub(crate) struct $name<'v>(Value<'v>);

        impl<'v> $name<'v> {
            fn element_ty() -> Ty {
                let mut types = vec![$(Ty::starlark_value::<$ty>()),*];
                if $strings {
                    types.push(Ty::string());
                }
                Ty::unions(types)
            }

            fn element_ok(value: Value<'v>) -> bool {
                $( value.downcast_ref::<$ty>().is_some() || )* ($strings && value.unpack_str().is_some())
            }

            fn json(&self) -> starlark::Result<Json> {
                match ListRef::from_value(self.0) {
                    Some(list) => list.iter().map(to_json).collect::<starlark::Result<Vec<_>>>().map(Json::Array),
                    None => to_json(self.0),
                }
            }
        }

        impl<'v> StarlarkTypeRepr for $name<'v> {
            type Canonical = Self;
            fn starlark_type_repr() -> Ty {
                let element = Self::element_ty();
                if $lists { Ty::union2(element.clone(), Ty::list(element)) } else { element }
            }
        }

        impl<'v> UnpackValue<'v> for $name<'v> {
            type Error = std::convert::Infallible;
            fn unpack_value_impl(value: Value<'v>) -> Result<Option<Self>, Self::Error> {
                if Self::element_ok(value) {
                    return Ok(Some(Self(value)));
                }
                if $lists {
                    if let Some(list) = ListRef::from_value(value) {
                        if list.iter().all(Self::element_ok) {
                            return Ok(Some(Self(value)));
                        }
                    }
                }
                Ok(None)
            }
        }
    };
}

// `card.update(cards, ...)`: a card, its key, or a list of either.
union_arg!(CardsArg, [Card], strings: true, lists: true);
// `to=`, `assignee=`: an agent, its name, or `"host"`.
union_arg!(AgentArg, [Agent], strings: true, lists: false);
// `about=`, `link=`: what a decision, notice or task is attached to.
union_arg!(SubjectArg, [Worktree, Card, Task, Run], strings: false, lists: true);
// `wait_any` / `wait_all` operands.
union_arg!(WaitableArg, [Task, Worker, Run], strings: false, lists: true);

fn subject_json(value: NoneOr<SubjectArg>) -> starlark::Result<Json> {
    match value.into_option() {
        Some(subject) => subject.json(),
        None => Ok(Json::Null),
    }
}

fn string_list(value: Option<Value>) -> starlark::Result<Option<Vec<String>>> {
    let Some(value) = value else { return Ok(None) };
    let list = ListRef::from_value(value)
        .ok_or_else(|| starlark::Error::new_other(anyhow::anyhow!("expected a list of strings")))?;
    list.iter()
        .map(|item| {
            item.unpack_str().map(str::to_owned).ok_or_else(|| {
                starlark::Error::new_other(anyhow::anyhow!("expected a list of strings"))
            })
        })
        .collect::<starlark::Result<Vec<_>>>()
        .map(Some)
}

fn kwargs_json<'v>(kwargs: &DictRef<'v>) -> starlark::Result<Json> {
    let mut pairs = Vec::new();
    for (key, value) in kwargs.iter() {
        let key = key.unpack_str().ok_or_else(|| {
            starlark::Error::new_other(anyhow::anyhow!("keyword names must be strings"))
        })?;
        pairs.push((key, value));
    }
    dict_to_json(pairs)
}

// ── Globals ────────────────────────────────────────────────────────────

/// Core functions, declarations and the value types usable in annotations. Namespaces are
/// added in `super::globals`.
#[starlark_module]
#[starlark_types(
    Card as Card, Worktree as Worktree, Agent as Agent, Task as Task, Worker as Worker, Run as Run,
    RunOutcome as RunOutcome, CheckResult as CheckResult, RebaseResult as RebaseResult,
    LandResult as LandResult, OpResult as OpResult, Answer as Answer, CommandResult as CommandResult,
    Event as Event, Choice as Choice, Item as Item, ItemAnswer as ItemAnswer
)]
pub(crate) fn core(builder: &mut GlobalsBuilder) {
    /// Declare the flow. Exactly one call per flow module.
    fn flow<'v>(
        #[starlark(require = named)] name: &str,
        #[starlark(require = named)] on: Value<'v>,
        #[starlark(require = named)] main: Value<'v>,
        #[starlark(require = named, default = NoneOr::None)] inputs: NoneOr<DictRef<'v>>,
        #[starlark(require = named, default = NoneOr::None)] key: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] limits: NoneOr<&Limits>,
        #[starlark(require = named, default = false)] self_trigger: bool,
        #[starlark(require = named, default = "")] description: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        let triggers = match ListRef::from_value(on) {
            Some(list) => list
                .iter()
                .map(trigger_of)
                .collect::<starlark::Result<Vec<_>>>()?,
            None => vec![trigger_of(on)?],
        };
        let mut declared = Vec::new();
        if let Some(inputs) = inputs.into_option() {
            for (input, param) in inputs.iter() {
                let input = input.unpack_str().ok_or_else(|| {
                    starlark::Error::new_other(anyhow::anyhow!("input names must be strings"))
                })?;
                let param = param.downcast_ref::<Param>().ok_or_else(|| {
                    starlark::Error::new_other(anyhow::anyhow!(
                        "input `{input}` must be a param.*()"
                    ))
                })?;
                declared.push((input.to_owned(), param.0.clone()));
            }
        }
        let decl = FlowDecl {
            name: name.to_owned(),
            description: description.to_owned(),
            triggers,
            inputs: declared,
            key: key.into_option().map(str::to_owned),
            limits: limits
                .into_option()
                .map(|l| l.0.clone())
                .unwrap_or_default(),
            self_trigger,
        };
        let ctx = context(eval).map_err(starlark::Error::new_other)?;
        if ctx.declaration.borrow().is_some() {
            return Err(starlark::Error::new_other(anyhow::anyhow!(
                "flow() is called more than once"
            )));
        }
        *ctx.declaration.borrow_mut() = Some(decl);
        eval.module().set(MAIN, main);
        Ok(NoneType)
    }

    /// Trigger: explicit start from the UI, the CLI or `flows.start`.
    fn start() -> starlark::Result<Trigger> {
        Ok(Trigger(TriggerSpec::Start))
    }

    /// Trigger: a calendar (`at="Mon..Fri 09:00"`) or an interval (`every="1h"`).
    fn schedule(
        #[starlark(require = named, default = NoneOr::None)] at: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] every: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] timezone: NoneOr<&str>,
    ) -> starlark::Result<Trigger> {
        Ok(Trigger(TriggerSpec::Schedule {
            at: at.into_option().map(str::to_owned),
            every: every.into_option().map(str::to_owned),
            timezone: timezone.into_option().map(str::to_owned),
        }))
    }

    /// Run limits narrowing its permissions and bounding cost.
    fn limits<'v>(
        #[starlark(require = named, default = NoneOr::None)] workers_per_day: NoneOr<i32>,
        #[starlark(require = named, default = NoneOr::None)] live_workers: NoneOr<i32>,
        #[starlark(require = named, default = NoneOr::None)] runs_per_minute: NoneOr<i32>,
        #[starlark(require = named, default = NoneOr::None)] live_runs: NoneOr<i32>,
        #[starlark(require = named, default = NoneOr::None)] wall_time: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] host_commands: NoneOr<Value<'v>>,
        #[starlark(require = named, default = NoneOr::None)] board: NoneOr<&str>,
    ) -> starlark::Result<Limits> {
        let count = |value: NoneOr<i32>| value.into_option().map(|v| v.max(0).cast_unsigned());
        Ok(Limits(LimitsSpec {
            workers_per_day: count(workers_per_day),
            live_workers: count(live_workers),
            runs_per_minute: count(runs_per_minute),
            live_runs: count(live_runs),
            wall_time: wall_time.into_option().map(str::to_owned),
            host_commands: string_list(host_commands.into_option())?.unwrap_or_default(),
            board: board.into_option().map(str::to_owned),
        }))
    }

    /// A choice for `ask.host`: `comment` is `none`, `optional` or `required`.
    fn choice(
        label: &str,
        #[starlark(require = named, default = "none")] comment: &str,
    ) -> starlark::Result<Choice> {
        Ok(Choice {
            label: label.to_owned(),
            comment: comment.to_owned(),
        })
    }

    /// A row for `ask.host(items=)`: a checkbox, ticked by default when `checked`, and a text
    /// field unless `input` is `none` (`required` needs text when the row is ticked).
    fn item(
        key: &str,
        label: &str,
        #[starlark(default = "")] description: &str,
        #[starlark(default = true)] checked: bool,
        #[starlark(default = "optional")] input: &str,
    ) -> starlark::Result<Item> {
        if !matches!(input, "none" | "optional" | "required") {
            return Err(starlark::Error::new_other(anyhow::anyhow!(
                "item input must be none, optional or required, not {input:?}"
            )));
        }
        Ok(Item {
            key: key.to_owned(),
            label: label.to_owned(),
            description: description.to_owned(),
            checked,
            input: input.to_owned(),
        })
    }

    /// Wait for the first of several tasks, workers or child runs; returns the finished one's
    /// index and value (`struct(index=, value=)`).
    fn wait_any<'v>(
        waitables: WaitableArg<'v>,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        let args = json!({"of": waitables.json()?, "timeout": timeout.into_option()});
        invoke(eval, "wait_any", args)
    }

    /// Wait for all of several tasks, workers or child runs; returns their final values in
    /// order (`Task` for tasks and workers, `RunOutcome` for runs). With `on_timeout="return"` a
    /// timeout returns them too, each unfinished one with `ok` False and the timeout in `error`.
    fn wait_all<'v>(
        waitables: WaitableArg<'v>,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] on_timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        let args = json!({"of": waitables.json()?, "timeout": timeout.into_option()});
        invoke(eval, "wait_all", with_on_timeout(args, on_timeout)?)
    }

    /// Wait for a workspace event matching a trigger.
    fn wait_event<'v>(
        trigger: &Trigger,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Event> {
        let args = json!({"trigger": trigger.0, "timeout": timeout.into_option()});
        invoke_as(eval, "wait_event", args)
    }

    fn sleep<'v>(duration: &str, eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<NoneType> {
        invoke_unit(eval, "sleep", json!({"duration": duration}))
    }

    /// Render a Library prompt with `{{name}}` variables.
    fn prompt<'v>(
        // Positional only, so a prompt may have a `{{name}}` variable.
        #[starlark(require = pos)] name: &str,
        #[starlark(kwargs)] vars: DictRef<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<String> {
        let args = json!({"name": name, "vars": kwargs_json(&vars)?});
        invoke_as(eval, "prompt", args)
    }

    /// End the run as failed with a message.
    fn fail(message: &str) -> starlark::Result<NoneType> {
        Err(starlark::Error::new_other(anyhow::anyhow!("{message}")))
    }
}

fn trigger_of(value: Value) -> starlark::Result<TriggerSpec> {
    value
        .downcast_ref::<Trigger>()
        .map(|trigger| trigger.0.clone())
        .ok_or_else(|| {
            starlark::Error::new_other(anyhow::anyhow!(
                "`on` takes triggers: start(), schedule(), card.moved(), ..."
            ))
        })
}

// ── param ──────────────────────────────────────────────────────────────

fn param(kind: ParamKind, description: &str, default: Option<Json>, choices: Vec<String>) -> Param {
    Param(ParamSpec {
        kind,
        description: description.to_owned(),
        default,
        choices,
    })
}

#[starlark_module]
pub(crate) fn param_module(builder: &mut GlobalsBuilder) {
    fn worktree(
        #[starlark(require = named, default = "")] description: &str,
    ) -> starlark::Result<Param> {
        Ok(param(ParamKind::Worktree, description, None, Vec::new()))
    }

    /// `default="attached"`: the worktree's attached agent (UI) or the caller (CLI).
    fn agent(
        #[starlark(require = named, default = NoneOr::None)] default: NoneOr<&str>,
        #[starlark(require = named, default = "")] description: &str,
    ) -> starlark::Result<Param> {
        Ok(param(
            ParamKind::Agent,
            description,
            opt(default.into_option()),
            Vec::new(),
        ))
    }

    fn card(
        #[starlark(require = named, default = "")] description: &str,
    ) -> starlark::Result<Param> {
        Ok(param(ParamKind::Card, description, None, Vec::new()))
    }

    fn string(
        #[starlark(require = named, default = NoneOr::None)] default: NoneOr<&str>,
        #[starlark(require = named, default = "")] description: &str,
    ) -> starlark::Result<Param> {
        Ok(param(
            ParamKind::Str,
            description,
            opt(default.into_option()),
            Vec::new(),
        ))
    }

    fn int(
        #[starlark(require = named, default = NoneOr::None)] default: NoneOr<i32>,
        #[starlark(require = named, default = "")] description: &str,
    ) -> starlark::Result<Param> {
        Ok(param(
            ParamKind::Int,
            description,
            default.into_option().map(Json::from),
            Vec::new(),
        ))
    }

    fn boolean(
        #[starlark(require = named, default = NoneOr::None)] default: NoneOr<bool>,
        #[starlark(require = named, default = "")] description: &str,
    ) -> starlark::Result<Param> {
        Ok(param(
            ParamKind::Bool,
            description,
            default.into_option().map(Json::from),
            Vec::new(),
        ))
    }

    fn choice<'v>(
        options: Value<'v>,
        #[starlark(require = named, default = NoneOr::None)] default: NoneOr<&str>,
        #[starlark(require = named, default = "")] description: &str,
    ) -> starlark::Result<Param> {
        let options = string_list(Some(options))?.unwrap_or_default();
        Ok(param(
            ParamKind::Choice,
            description,
            opt(default.into_option()),
            options,
        ))
    }
}

// ── card ───────────────────────────────────────────────────────────────

#[starlark_module]
pub(crate) fn card_module(builder: &mut GlobalsBuilder) {
    fn get<'v>(key: &str, eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<Card> {
        invoke_as(eval, "card.get", json!({"key": key}))
    }

    /// Create a card on the project's board; `column` is a role or a column name.
    fn create<'v>(
        #[starlark(require = named)] title: &str,
        #[starlark(require = named, default = "backlog")] column: &str,
        #[starlark(require = named, default = "")] description: &str,
        #[starlark(require = named, default = NoneOr::None)] labels: NoneOr<Value<'v>>,
        #[starlark(require = named, default = NoneOr::None)] assignee: NoneOr<AgentArg<'v>>,
        #[starlark(require = named, default = NoneOr::None)] link: NoneOr<SubjectArg<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Card> {
        let args = json!({
            "title": title,
            "column": column,
            "description": description,
            "labels": string_list(labels.into_option())?,
            "assignee": match assignee.into_option() { Some(a) => a.json()?, None => Json::Null },
            "link": subject_json(link)?,
        });
        invoke_as(eval, "card.create", args)
    }

    /// Change several cards at once, each change optional. `labels` adds labels; `comment` posts
    /// one comment per card. Returns the cards after the change.
    fn update<'v>(
        cards: CardsArg<'v>,
        #[starlark(require = named, default = NoneOr::None)] column: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] assignee: NoneOr<AgentArg<'v>>,
        #[starlark(require = named, default = NoneOr::None)] labels: NoneOr<Value<'v>>,
        #[starlark(require = named, default = NoneOr::None)] comment: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Vec<Card>> {
        let args = json!({
            "cards": cards.json()?,
            "column": column.into_option(),
            "assignee": match assignee.into_option() { Some(a) => a.json()?, None => Json::Null },
            "labels": string_list(labels.into_option())?,
            "comment": comment.into_option(),
        });
        invoke_as(eval, "card.update", args)
    }

    fn comment<'v>(
        cards: CardsArg<'v>,
        text: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        invoke_unit(
            eval,
            "card.comment",
            json!({"cards": cards.json()?, "text": text}),
        )
    }

    fn check_add<'v>(
        card: CardsArg<'v>,
        text: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        invoke_unit(
            eval,
            "card.check_add",
            json!({"cards": card.json()?, "text": text}),
        )
    }

    /// Link a worktree, task, run or card to cards.
    fn link<'v>(
        cards: CardsArg<'v>,
        target: SubjectArg<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        invoke_unit(
            eval,
            "card.link",
            json!({"cards": cards.json()?, "target": target.json()?}),
        )
    }

    /// Wait until a card is in a column (role or name); satisfied at once if it already is.
    fn wait_column<'v>(
        card: CardsArg<'v>,
        column: &str,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Card> {
        let args =
            json!({"cards": card.json()?, "column": column, "timeout": timeout.into_option()});
        invoke_as(eval, "card.wait_column", args)
    }

    // Triggers. Filters are optional; columns are roles or names.
    fn created(
        #[starlark(require = named, default = NoneOr::None)] column: NoneOr<&str>,
    ) -> starlark::Result<Trigger> {
        Ok(event_trigger(
            "card.created",
            &[("column", opt(column.into_option()))],
        ))
    }
    fn moved(
        #[starlark(require = named, default = NoneOr::None)] to: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] source: NoneOr<&str>,
    ) -> starlark::Result<Trigger> {
        Ok(event_trigger(
            "card.moved",
            &[
                ("to", opt(to.into_option())),
                ("from", opt(source.into_option())),
            ],
        ))
    }
    fn assigned(
        #[starlark(require = named, default = NoneOr::None)] to: NoneOr<&str>,
    ) -> starlark::Result<Trigger> {
        Ok(event_trigger(
            "card.assigned",
            &[("to", opt(to.into_option()))],
        ))
    }
    fn labeled(
        #[starlark(require = named, default = NoneOr::None)] label: NoneOr<&str>,
    ) -> starlark::Result<Trigger> {
        Ok(event_trigger(
            "card.labeled",
            &[("label", opt(label.into_option()))],
        ))
    }
    fn commented() -> starlark::Result<Trigger> {
        Ok(event_trigger("card.commented", &[]))
    }
}

// ── task ───────────────────────────────────────────────────────────────

#[starlark_module]
pub(crate) fn task_module(builder: &mut GlobalsBuilder) {
    /// Send a task. `result` declares structured fields: `{"verdict": ["approve", "changes"],
    /// "notes": "text"}` (a list is an enum, `"text"` free text). `wait=True` blocks until the
    /// task is done on a head that passed the gate; otherwise the project's gate setting applies.
    /// `on_timeout="return"`: a timeout returns the open task instead of failing the run.
    fn send<'v>(
        #[starlark(require = named)] to: AgentArg<'v>,
        #[starlark(require = named)] text: &str,
        #[starlark(require = named, default = NoneOr::None)] link: NoneOr<SubjectArg<'v>>,
        #[starlark(require = named, default = NoneOr::None)] result: NoneOr<DictRef<'v>>,
        #[starlark(require = named, default = false)] wait: bool,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] on_timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Task> {
        let args = json!({
            "to": to.json()?,
            "text": text,
            "link": subject_json(link)?,
            "result": match result.into_option() { Some(r) => kwargs_json(&r)?, None => Json::Null },
            "wait": wait,
            "timeout": timeout.into_option(),
        });
        invoke_as(eval, "task.send", with_on_timeout(args, on_timeout)?)
    }

    /// Follow up on a task (reopens a finished one before returning).
    fn followup<'v>(
        task: &Task,
        text: &str,
        #[starlark(require = named, default = false)] wait: bool,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] on_timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Task> {
        let args =
            json!({"task": task.id, "text": text, "wait": wait, "timeout": timeout.into_option()});
        invoke_as(eval, "task.followup", with_on_timeout(args, on_timeout)?)
    }

    fn cancel<'v>(task: &Task, eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<NoneType> {
        invoke_unit(eval, "task.cancel", json!({"task": task.id}))
    }

    fn get<'v>(id: &str, eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<Task> {
        invoke_as(eval, "task.get", json!({"task": id}))
    }

    /// Wait until the task is finished; satisfied at once if it already is. With
    /// `on_timeout="return"` a timeout returns the task still open, `ok` False and the timeout
    /// in `error`; otherwise it fails the run.
    fn wait_finished<'v>(
        task: &Task,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] on_timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Task> {
        let args = json!({"task": task.id, "timeout": timeout.into_option()});
        invoke_as(eval, "task.wait", with_on_timeout(args, on_timeout)?)
    }

    // Triggers.
    fn finished(
        #[starlark(require = named, default = NoneOr::None)] status: NoneOr<&str>,
    ) -> starlark::Result<Trigger> {
        Ok(event_trigger(
            "task.finished",
            &[("status", opt(status.into_option()))],
        ))
    }
    fn sent(
        #[starlark(require = named, default = NoneOr::None)] to: NoneOr<&str>,
    ) -> starlark::Result<Trigger> {
        Ok(event_trigger("task.sent", &[("to", opt(to.into_option()))]))
    }
}

// ── worker ─────────────────────────────────────────────────────────────

#[starlark_module]
pub(crate) fn worker_module(builder: &mut GlobalsBuilder) {
    /// Spawn a worker from a template with a task; the run is its parent in the agent tree.
    fn spawn<'v>(
        #[starlark(require = named)] template: &str,
        #[starlark(require = named)] task: &str,
        #[starlark(require = named, default = NoneOr::None)] worktree: NoneOr<&Worktree>,
        #[starlark(require = named, default = false)] one_shot: bool,
        #[starlark(require = named, default = NoneOr::None)] result: NoneOr<DictRef<'v>>,
        #[starlark(require = named, default = false)] wait: bool,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] on_timeout: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] name: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Worker> {
        let args = json!({
            "template": template,
            "task": task,
            "worktree": worktree.into_option().map(|wt| wt.id.clone()),
            "one_shot": one_shot,
            "result": match result.into_option() { Some(r) => kwargs_json(&r)?, None => Json::Null },
            "wait": wait,
            "timeout": timeout.into_option(),
            "name": name.into_option(),
        });
        invoke_as(eval, "worker.spawn", with_on_timeout(args, on_timeout)?)
    }
}

// ── flow ───────────────────────────────────────────────────────────────

#[starlark_module]
pub(crate) fn flow_module(builder: &mut GlobalsBuilder) {
    /// Start a child run of a flow in the same project; inputs by name. The namespace is `flows`
    /// because `flow(...)` is the declaration.
    fn start<'v>(
        // Positional only, so a flow may have an input called `name`.
        #[starlark(require = pos)] name: &str,
        #[starlark(kwargs)] inputs: DictRef<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Run> {
        let args = json!({"flow": name, "inputs": kwargs_json(&inputs)?});
        invoke_as(eval, "flows.start", args)
    }
}

// ── agent ──────────────────────────────────────────────────────────────

#[starlark_module]
pub(crate) fn agent_module(builder: &mut GlobalsBuilder) {
    fn get<'v>(name: &str, eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<Agent> {
        invoke_as(eval, "agent.get", json!({"name": name}))
    }

    /// Type text into an agent's prompt and submit it.
    fn prompt<'v>(
        agent: AgentArg<'v>,
        text: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        invoke_unit(
            eval,
            "agent.prompt",
            json!({"agent": agent.json()?, "text": text}),
        )
    }

    fn stop<'v>(
        agent: AgentArg<'v>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        invoke_unit(eval, "agent.stop", json!({"agent": agent.json()?}))
    }

    /// Agents attached to a worktree.
    fn attached<'v>(
        worktree: &Worktree,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Vec<Agent>> {
        invoke_as(eval, "agent.attached", json!({"worktree": worktree.id}))
    }
}

// ── worktree ───────────────────────────────────────────────────────────

#[starlark_module]
pub(crate) fn worktree_module(builder: &mut GlobalsBuilder) {
    /// Read a worktree (fresh `cards` and `head`) by ID or name.
    fn get<'v>(id: &str, eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<Worktree> {
        invoke_as(eval, "worktree.get", json!({"worktree": id}))
    }

    fn create<'v>(
        #[starlark(require = named)] name: &str,
        #[starlark(require = named, default = "main")] base: &str,
        #[starlark(require = named, default = NoneOr::None)] cards: NoneOr<CardsArg<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Worktree> {
        let cards = match cards.into_option() {
            Some(cards) => cards.json()?,
            None => Json::Null,
        };
        invoke_as(
            eval,
            "worktree.create",
            json!({"name": name, "base": base, "cards": cards}),
        )
    }

    // Triggers.
    fn created() -> starlark::Result<Trigger> {
        Ok(event_trigger("worktree.created", &[]))
    }
    fn removed() -> starlark::Result<Trigger> {
        Ok(event_trigger("worktree.removed", &[]))
    }
    fn landed() -> starlark::Result<Trigger> {
        Ok(event_trigger("worktree.landed", &[]))
    }
}

// ── checks ─────────────────────────────────────────────────────────────

#[starlark_module]
pub(crate) fn checks_module(builder: &mut GlobalsBuilder) {
    /// Run the project's checks on the worktree's head and wait for the verdict.
    fn run<'v>(
        worktree: &Worktree,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<CheckResult> {
        invoke_as(
            eval,
            "checks.run",
            json!({"worktree": worktree.id, "timeout": timeout.into_option()}),
        )
    }

    fn finished(
        #[starlark(require = named, default = NoneOr::None)] passed: NoneOr<bool>,
    ) -> starlark::Result<Trigger> {
        Ok(event_trigger(
            "check.finished",
            &[("passed", passed.into_option().map(Json::Bool))],
        ))
    }
}

// ── ask / notify / host ────────────────────────────────────────────────

#[starlark_module]
pub(crate) fn ask_module(builder: &mut GlobalsBuilder) {
    /// Ask the user in the Inbox and wait for the answer. `choices` maps keys to labels or
    /// `choice(...)`; without choices it is an open question and `comment` must not be `none`.
    /// With choices, give `comment` on each `choice(...)`, not here.
    /// `deadline` with `default`: the default choice answers when the deadline passes.
    /// `items` are rows of `item(...)` answered with the choice: `Answer.items` holds each
    /// row's tick and text in the asked order.
    fn host<'v>(
        #[starlark(require = named)] text: &str,
        #[starlark(require = named, default = NoneOr::None)] about: NoneOr<SubjectArg<'v>>,
        #[starlark(require = named, default = NoneOr::None)] title: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] choices: NoneOr<DictRef<'v>>,
        #[starlark(require = named, default = NoneOr::None)] items: NoneOr<UnpackList<&'v Item>>,
        #[starlark(require = named, default = "none")] comment: &str,
        #[starlark(require = named, default = NoneOr::None)] deadline: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] default: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Answer> {
        let mut options = Vec::new();
        if let Some(choices) = choices.into_option() {
            for (key, value) in choices.iter() {
                let key = key.unpack_str().ok_or_else(|| {
                    starlark::Error::new_other(anyhow::anyhow!("choice keys must be strings"))
                })?;
                let (label, comment) = match (value.unpack_str(), value.downcast_ref::<Choice>()) {
                    (Some(label), _) => (label.to_owned(), "none".to_owned()),
                    (None, Some(choice)) => (choice.label.clone(), choice.comment.clone()),
                    _ => {
                        return Err(starlark::Error::new_other(anyhow::anyhow!(
                            "choice `{key}` must be a label or choice()"
                        )));
                    }
                };
                options.push(json!({"key": key, "label": label, "comment": comment}));
            }
        }
        // The Inbox refuses this too; failing here lets flow tests and dry runs show it.
        if !options.is_empty() && comment != "none" {
            return Err(starlark::Error::new_other(anyhow::anyhow!(
                "ask.host with choices takes no comment=: give it on a choice, choice(\"...\", comment={comment:?})"
            )));
        }
        let args = json!({
            "text": text,
            "title": title.into_option(),
            "about": subject_json(about)?,
            "choices": options,
            "items": items.into_option().map_or_else(Vec::new, |items| items.items.iter().map(|item| json!({
                "key": item.key,
                "label": item.label,
                "description": item.description,
                "checked": item.checked,
                "input": item.input,
            })).collect()),
            "comment": comment,
            "deadline": deadline.into_option(),
            "default": default.into_option(),
        });
        invoke_as(eval, "ask.host", args)
    }
}

#[starlark_module]
pub(crate) fn notify_module(builder: &mut GlobalsBuilder) {
    /// A notice to the user, which stays in the Inbox until they dismiss it. The first line is its
    /// title.
    fn host<'v>(
        text: &str,
        #[starlark(require = named, default = NoneOr::None)] about: NoneOr<SubjectArg<'v>>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<NoneType> {
        invoke_unit(
            eval,
            "notify.host",
            json!({"text": text, "about": subject_json(about)?}),
        )
    }
}

#[starlark_module]
pub(crate) fn host_module(builder: &mut GlobalsBuilder) {
    /// Run an allowlisted host command outside the sandbox. Values reach it only as arguments
    /// and environment variables, never by text substitution. `cwd` defaults to the project.
    fn run<'v>(
        command: &str,
        #[starlark(default = NoneOr::None)] args: NoneOr<Value<'v>>,
        #[starlark(require = named, default = NoneOr::None)] env: NoneOr<DictRef<'v>>,
        #[starlark(require = named, default = NoneOr::None)] cwd: NoneOr<&Worktree>,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<CommandResult> {
        let call = json!({
            "command": command,
            "args": string_list(args.into_option())?.unwrap_or_default(),
            "env": match env.into_option() { Some(e) => kwargs_json(&e)?, None => json!({}) },
            "cwd": cwd.into_option().map(|wt| wt.id.clone()),
            "timeout": timeout.into_option(),
        });
        invoke_as(eval, "host.run", call)
    }
}
