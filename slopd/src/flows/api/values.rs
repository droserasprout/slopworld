//! Typed values a flow reads: workspace records (cards, worktrees, agents, tasks), handles it
//! waits on (workers, child runs) and call results (rebase, checks, answers, commands).
//!
//! Every type has a fixed attribute set exposed through a strict `attr_ty`, so the save-time
//! typecheck rejects attribute typos and wrong attribute types before a flow has side effects.
//! Free-form payloads (a task's structured `fields`, a child run's `value`) stay `Any`.
//!
//! Journal encoding (`serde_json`): a record serializes as an object with a `"$type"` tag and
//! its fields; [`from_json`] turns tagged objects back into typed values and other objects into
//! structs. Arguments carry [`Reference`]s, not whole records, so journals stay small.

use std::fmt;

use allocative::Allocative;
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{Map, Value as Json, json};
use starlark::any::ProvidesStaticType;
use starlark::environment::{Methods, MethodsBuilder};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::typing::Ty;
use starlark::values::list::AllocList;
use starlark::values::none::NoneOr;
use starlark::values::structs::AllocStruct;
use starlark::values::{Heap, StarlarkValue, Value, ValueLike, starlark_value};

use super::call::{invoke, invoke_as, with_on_timeout};

// ── Field mapping ──────────────────────────────────────────────────────

/// A Rust field type exposed as a Starlark attribute: its static type and its value.
pub(crate) trait Field {
    fn ty() -> Ty;
    fn alloc<'v>(&self, heap: Heap<'v>) -> Value<'v>;
}

impl Field for String {
    fn ty() -> Ty {
        Ty::string()
    }
    fn alloc<'v>(&self, heap: Heap<'v>) -> Value<'v> {
        heap.alloc(self.as_str())
    }
}

impl Field for bool {
    fn ty() -> Ty {
        Ty::bool()
    }
    fn alloc<'v>(&self, _heap: Heap<'v>) -> Value<'v> {
        Value::new_bool(*self)
    }
}

impl Field for i64 {
    fn ty() -> Ty {
        Ty::int()
    }
    fn alloc<'v>(&self, heap: Heap<'v>) -> Value<'v> {
        heap.alloc(*self)
    }
}

impl<T: Field> Field for Option<T> {
    fn ty() -> Ty {
        Ty::union2(T::ty(), Ty::none())
    }
    fn alloc<'v>(&self, heap: Heap<'v>) -> Value<'v> {
        match self {
            Some(value) => value.alloc(heap),
            None => Value::new_none(),
        }
    }
}

impl<T: Field> Field for Vec<T> {
    fn ty() -> Ty {
        Ty::list(T::ty())
    }
    fn alloc<'v>(&self, heap: Heap<'v>) -> Value<'v> {
        heap.alloc(AllocList(self.iter().map(|item| item.alloc(heap))))
    }
}

/// Free-form JSON (`Any`): structured task fields, child run values.
impl Field for Json {
    fn ty() -> Ty {
        Ty::any()
    }
    fn alloc<'v>(&self, heap: Heap<'v>) -> Value<'v> {
        from_json(heap, self)
    }
}

// ── JSON <-> Starlark ──────────────────────────────────────────────────

/// Decodes a recorded result: `"$type"` objects become typed values, other objects structs,
/// arrays lists. An unknown or malformed `"$type"` stays a struct, so an old journal never
/// fails to decode; typed API functions decode with `invoke_as` instead.
pub(crate) fn from_json<'v>(heap: Heap<'v>, json: &Json) -> Value<'v> {
    match json {
        Json::Null => Value::new_none(),
        Json::Bool(b) => Value::new_bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => heap.alloc(i),
            None => heap.alloc(n.as_f64().unwrap_or_default()),
        },
        Json::String(s) => heap.alloc(s.as_str()),
        Json::Array(items) => heap.alloc(AllocList(items.iter().map(|item| from_json(heap, item)))),
        Json::Object(map) => match map.get("$type").and_then(Json::as_str) {
            Some(tag) => typed(heap, tag, json).unwrap_or_else(|| alloc_struct(heap, map)),
            None => alloc_struct(heap, map),
        },
    }
}

fn alloc_struct<'v>(heap: Heap<'v>, map: &Map<String, Json>) -> Value<'v> {
    heap.alloc(AllocStruct(
        map.iter()
            .filter(|(key, _)| *key != "$type")
            .map(|(key, value)| (key.as_str(), from_json(heap, value))),
    ))
}

/// Encodes an argument value: typed values as references, the rest as plain JSON.
pub(crate) fn to_json(value: Value) -> starlark::Result<Json> {
    if let Some(reference) = Reference::of(value) {
        return Ok(reference);
    }
    value.to_json_value().map_err(starlark::Error::new_other)
}

/// Dict arguments (`result=`, `**inputs`, `env=`) as a JSON object, typed values as references.
pub(crate) fn dict_to_json<'v>(
    pairs: impl IntoIterator<Item = (&'v str, Value<'v>)>,
) -> starlark::Result<Json> {
    let mut map = Map::new();
    for (key, value) in pairs {
        map.insert(key.to_owned(), to_json(value)?);
    }
    Ok(Json::Object(map))
}

/// The compact argument form of a typed value: `{"$ref": "worktree", "id": ".."}`. The executor
/// resolves references against live state, so a journaled argument never carries a snapshot.
pub(crate) struct Reference;

impl Reference {
    pub(crate) fn of(value: Value) -> Option<Json> {
        if let Some(card) = value.downcast_ref::<Card>() {
            return Some(json!({"$ref": "card", "id": card.id, "key": card.key}));
        }
        if let Some(wt) = value.downcast_ref::<Worktree>() {
            return Some(json!({"$ref": "worktree", "id": wt.id}));
        }
        if let Some(agent) = value.downcast_ref::<Agent>() {
            return Some(json!({"$ref": "agent", "id": agent.id, "name": agent.name}));
        }
        if let Some(task) = value.downcast_ref::<Task>() {
            return Some(json!({"$ref": "task", "id": task.id}));
        }
        if let Some(worker) = value.downcast_ref::<Worker>() {
            return Some(
                json!({"$ref": "worker", "task": worker.task.id, "agent": worker.agent.id}),
            );
        }
        if let Some(run) = value.downcast_ref::<Run>() {
            return Some(json!({"$ref": "run", "id": run.id}));
        }
        if let Some(choice) = value.downcast_ref::<Choice>() {
            return Some(serde_json::to_value(choice).unwrap_or(Json::Null));
        }
        if let Some(item) = value.downcast_ref::<Item>() {
            return Some(serde_json::to_value(item).unwrap_or(Json::Null));
        }
        if let Some(item) = value.downcast_ref::<ItemAnswer>() {
            return Some(serde_json::to_value(item).unwrap_or(Json::Null));
        }
        None
    }
}

// ── Records ────────────────────────────────────────────────────────────

/// Declares a typed record: a plain struct with serde, a Starlark type whose attributes are
/// exactly its fields (strict `attr_ty`), an optional methods table, and journal decoding.
macro_rules! record {
    (
        $(#[$doc:meta])*
        $name:ident $(methods $methods:ident)? {
            $( $(#[$fdoc:meta])* $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$doc])*
        #[derive(Clone, Debug, Default, PartialEq, Deserialize, ProvidesStaticType, Allocative)]
        pub(crate) struct $name {
            $( $(#[$fdoc])* #[allocative(skip)] #[serde(default)] pub(crate) $field: $ty, )*
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut map = serializer.serialize_map(None)?;
                map.serialize_entry("$type", stringify!($name))?;
                $( map.serialize_entry(stringify!($field), &self.$field)?; )*
                map.end()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                write!(f, "<{} {}>", stringify!($name), self.label())
            }
        }

        starlark::starlark_simple_value!($name);

        #[starlark_value(type = stringify!($name))]
        impl<'v> StarlarkValue<'v> for $name {
            $(
            fn get_methods() -> Option<&'static Methods> {
                Some($methods.methods())
            }
            )?

            fn get_attr(&self, attribute: &str, heap: Heap<'v>) -> Option<Value<'v>> {
                match attribute {
                    $( stringify!($field) => Some(Field::alloc(&self.$field, heap)), )*
                    _ => None,
                }
            }

            fn has_attr(&self, attribute: &str, _heap: Heap<'v>) -> bool {
                matches!(attribute, $( stringify!($field) )|*)
            }

            fn dir_attr(&self) -> Vec<String> {
                vec![$( stringify!($field).to_owned() ),*]
            }

            // Strict: an attribute not listed here (or among the methods) is a type error.
            fn attr_ty(attribute: &str) -> Option<Ty> {
                match attribute {
                    $( stringify!($field) => Some(<$ty as Field>::ty()), )*
                    _ => None,
                }
            }
        }

        impl Field for $name {
            fn ty() -> Ty {
                Ty::starlark_value::<$name>()
            }
            fn alloc<'v>(&self, heap: Heap<'v>) -> Value<'v> {
                heap.alloc(self.clone())
            }
        }
    };
}

/// Typed decoding of a `"$type"` object; `None` keeps it a struct.
fn typed<'v>(heap: Heap<'v>, tag: &str, json: &Json) -> Option<Value<'v>> {
    fn decode<'v, T: for<'de> Deserialize<'de> + Field>(
        heap: Heap<'v>,
        json: &Json,
    ) -> Option<Value<'v>> {
        serde_json::from_value::<T>(json.clone())
            .ok()
            .map(|value| value.alloc(heap))
    }
    match tag {
        "Card" => decode::<Card>(heap, json),
        "Worktree" => decode::<Worktree>(heap, json),
        "Agent" => decode::<Agent>(heap, json),
        "Task" => decode::<Task>(heap, json),
        "Worker" => decode::<Worker>(heap, json),
        "Run" => decode::<Run>(heap, json),
        "RunOutcome" => decode::<RunOutcome>(heap, json),
        "CheckResult" => decode::<CheckResult>(heap, json),
        "RebaseResult" => decode::<RebaseResult>(heap, json),
        "LandResult" => decode::<LandResult>(heap, json),
        "OpResult" => decode::<OpResult>(heap, json),
        "Answer" => decode::<Answer>(heap, json),
        "CommandResult" => decode::<CommandResult>(heap, json),
        "Event" => decode::<Event>(heap, json),
        "Choice" => decode::<Choice>(heap, json),
        "Item" => decode::<Item>(heap, json),
        "ItemAnswer" => decode::<ItemAnswer>(heap, json),
        _ => None,
    }
}

record! {
    /// A board card, as read when the call that returned it ran.
    Card {
        id: String,
        /// `SW-42`.
        key: String,
        title: String,
        /// The column's role (`backlog`, `ready`, `in_progress`, `review`, `blocked`, `done`)
        /// when it has one, else its name.
        column: String,
        column_name: String,
        /// `host`, an agent name, or None.
        assignee: Option<String>,
        labels: Vec<String>,
        /// `low`, `medium`, `high`, `urgent`, or None.
        priority: Option<String>,
        project: String,
    }
}

record! {
    /// A worktree. `cards` are the cards linking it, read with the worktree.
    Worktree methods WORKTREE_METHODS {
        id: String,
        name: String,
        project: String,
        branch: String,
        base: String,
        /// Commit id of the branch tip when read.
        head: String,
        cards: Vec<Card>,
    }
}

record! {
    /// A durable or one-shot agent session.
    Agent {
        /// Stable identity (survives renames).
        id: String,
        name: String,
        template: Option<String>,
    }
}

record! {
    /// A task, as read when the call that returned it ran.
    Task methods TASK_METHODS {
        id: String,
        /// `queued`, `accepted`, `working`, `checking`, `done`, `failed`, `canceled`.
        status: String,
        /// Sender name (`host`, an agent, or `flow:NAME#RUN`).
        sender: String,
        recipient: String,
        /// The recipient's last result note.
        note: Option<String>,
        /// Structured result fields (`slopctl task finish --field`), empty until finished.
        fields: Json,
        /// True when finished as done; with `wait=True`, also on a head that passed the gate.
        ok: bool,
        /// Empty when `ok`; otherwise one line saying why: `failed: REASON` (the gate's
        /// recorded reason when it failed the task, else the note's first line), `cancelled`,
        /// `checks failed after N attempts`, `gate skipped: REASON`, `not finished: STATUS`,
        /// `task gone` (removed before a `wait=True` call read it).
        error: String,
    }
}

record! {
    /// A worker spawned by the run, with the task it was given.
    Worker methods WORKER_METHODS {
        agent: Agent,
        task: Task,
    }
}

record! {
    /// A child run started with `flows.start`.
    Run methods RUN_METHODS {
        id: String,
        flow: String,
        status: String,
    }
}

record! {
    /// A finished child run.
    RunOutcome {
        id: String,
        /// `done`, `failed`, `cancelled`; `running` when `wait_all` timed out first.
        status: String,
        ok: bool,
        /// The child's `main` return value.
        value: Json,
        error: Option<String>,
    }
}

record! {
    /// The verdict of a project check round on a worktree.
    CheckResult {
        passed: bool,
        /// Failed checks with their output tails; empty when passed.
        summary: String,
        head: String,
        runs: Vec<String>,
    }
}

record! {
    /// An expected failure is a value: `ok` false with `error` set, never a raised error.
    RebaseResult {
        ok: bool,
        /// False when the branch already contained the target.
        moved: bool,
        error: String,
        head: String,
    }
}

record! {
    LandResult {
        ok: bool,
        error: String,
        /// The target's new tip.
        head: String,
    }
}

record! {
    OpResult {
        ok: bool,
        error: String,
    }
}

record! {
    /// The user's answer to `ask.host`.
    Answer {
        decision: String,
        choice: String,
        /// Empty when no comment was given.
        comment: String,
        /// `host`, or `deadline` when the default choice applied.
        by: String,
        expired: bool,
        /// Every item asked, in the asked order; empty when the ask had none.
        items: Vec<ItemAnswer>,
    }
}

record! {
    /// `host.run` outcome; a non-zero exit is a value, not an error.
    CommandResult {
        ok: bool,
        code: i64,
        stdout: String,
        stderr: String,
    }
}

record! {
    /// A workspace event a run was triggered by or waited for (see `flows::events`).
    Event {
        seq: i64,
        /// `board` or `workspace`: the outbox the sequence belongs to.
        source: String,
        /// `card.moved`, `task.finished`, ... (`flows::events::EventKind::name`).
        kind: String,
        project: String,
        actor: String,
        card: Option<Card>,
        task: Option<Task>,
        worktree: Option<Worktree>,
        check: Option<CheckResult>,
        /// Kind-specific details (`from`, `to` of a move; a comment's text).
        details: Json,
    }
}

record! {
    /// One choice of `ask.host`, built by `choice(label, comment=)`.
    Choice {
        label: String,
        /// `none`, `optional` or `required`.
        comment: String,
    }
}

record! {
    /// One row of `ask.host(items=)`, built by `item(key, label, ...)`: a checkbox ticked by
    /// default when `checked`, with a text field unless `input` is `none`.
    Item {
        key: String,
        label: String,
        description: String,
        checked: bool,
        /// `none`, `optional` or `required` (required only when the row is ticked).
        input: String,
    }
}

record! {
    /// One answered row of `ask.host(items=)`.
    ItemAnswer {
        key: String,
        checked: bool,
        /// Empty when nothing was written.
        text: String,
    }
}

impl Card {
    fn label(&self) -> &str {
        &self.key
    }
}
impl Worktree {
    fn label(&self) -> &str {
        &self.name
    }
}
impl Agent {
    fn label(&self) -> &str {
        &self.name
    }
}
impl Task {
    fn label(&self) -> &str {
        &self.id
    }
}
impl Worker {
    fn label(&self) -> &str {
        &self.agent.name
    }
}
impl Run {
    fn label(&self) -> &str {
        &self.id
    }
}
impl RunOutcome {
    fn label(&self) -> &str {
        &self.status
    }
}
impl CheckResult {
    fn label(&self) -> &str {
        if self.passed { "passed" } else { "failed" }
    }
}
impl RebaseResult {
    fn label(&self) -> &str {
        if self.ok { "ok" } else { &self.error }
    }
}
impl LandResult {
    fn label(&self) -> &str {
        if self.ok { "ok" } else { &self.error }
    }
}
impl OpResult {
    fn label(&self) -> &str {
        if self.ok { "ok" } else { &self.error }
    }
}
impl Answer {
    fn label(&self) -> &str {
        &self.choice
    }
}
impl CommandResult {
    fn label(&self) -> &str {
        if self.ok { "ok" } else { "failed" }
    }
}
impl Event {
    fn label(&self) -> &str {
        &self.kind
    }
}
impl Choice {
    fn label(&self) -> &str {
        &self.label
    }
}
impl Item {
    fn label(&self) -> &str {
        &self.label
    }
}
impl ItemAnswer {
    fn label(&self) -> &str {
        &self.key
    }
}

// ── Methods ────────────────────────────────────────────────────────────
// Methods are API calls like any other: journaled under `<type>.<method>`.

#[starlark_module]
fn worktree_methods(builder: &mut MethodsBuilder) {
    /// Rebase the worktree's branch onto `onto`. A conflict aborts the rebase and returns
    /// `ok=False` with the conflicting paths in `error`.
    fn rebase<'v>(
        this: &Worktree,
        #[starlark(require = named, default = "main")] onto: &str,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<RebaseResult> {
        invoke_as(
            eval,
            "worktree.rebase",
            json!({"worktree": this.id, "onto": onto}),
        )
    }

    /// Fast-forward the project's main branch to the worktree (SW-504 land: blockers, cards,
    /// cleanup). Refusals are values.
    fn land<'v>(
        this: &Worktree,
        #[starlark(require = named, default = NoneOr::None)] expected_head: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<LandResult> {
        // Keep the original argument shape when replaying an unpinned land.
        let args = match expected_head.into_option() {
            Some(head) => json!({"worktree": this.id, "expected_head": head}),
            None => json!({"worktree": this.id}),
        };
        invoke_as(eval, "worktree.land", args)
    }

    fn remove<'v>(this: &Worktree, eval: &mut Evaluator<'v, '_, '_>) -> starlark::Result<OpResult> {
        invoke_as(eval, "worktree.remove", json!({"worktree": this.id}))
    }
}

#[starlark_module]
fn task_methods(builder: &mut MethodsBuilder) {
    /// Wait until the task is finished (done, failed or canceled); does not change its gate.
    /// `on_timeout` as for `task.wait_finished`.
    fn wait<'v>(
        this: &Task,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] on_timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Task> {
        let args = json!({"task": this.id, "timeout": timeout.into_option()});
        invoke_as(eval, "task.wait", with_on_timeout(args, on_timeout)?)
    }
}

#[starlark_module]
fn worker_methods(builder: &mut MethodsBuilder) {
    /// Wait for the worker's task and return its structured result fields as a struct.
    /// A task that ends other than done, or a timeout, fails the run.
    fn result<'v>(
        this: &Worker,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        invoke(
            eval,
            "worker.result",
            json!({"task": this.task.id, "timeout": timeout.into_option()}),
        )
    }

    /// Wait for the worker's task to finish and return it, whatever its status. `on_timeout`
    /// as for `task.wait_finished`.
    fn wait<'v>(
        this: &Worker,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        #[starlark(require = named, default = NoneOr::None)] on_timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Task> {
        let args = json!({"task": this.task.id, "timeout": timeout.into_option()});
        invoke_as(eval, "task.wait", with_on_timeout(args, on_timeout)?)
    }
}

#[starlark_module]
fn run_methods(builder: &mut MethodsBuilder) {
    /// Wait for the child run to end.
    fn wait<'v>(
        this: &Run,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<RunOutcome> {
        invoke_as(
            eval,
            "run.wait",
            json!({"run": this.id, "timeout": timeout.into_option()}),
        )
    }

    /// Wait for the child run and return its value; a failed or cancelled child fails this run.
    fn result<'v>(
        this: &Run,
        #[starlark(require = named, default = NoneOr::None)] timeout: NoneOr<&str>,
        eval: &mut Evaluator<'v, '_, '_>,
    ) -> starlark::Result<Value<'v>> {
        invoke(
            eval,
            "run.result",
            json!({"run": this.id, "timeout": timeout.into_option()}),
        )
    }
}

starlark::methods_static!(WORKTREE_METHODS = worktree_methods);
starlark::methods_static!(TASK_METHODS = task_methods);
starlark::methods_static!(WORKER_METHODS = worker_methods);
starlark::methods_static!(RUN_METHODS = run_methods);
