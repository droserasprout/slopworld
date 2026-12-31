//! The save-time check pipeline: the daemon is the only checker, so the editor, `slopctl flow
//! check` and enabling a flow all read these diagnostics.
//!
//! Stages in order: `syntax` (the parser;
//! nothing else runs when it fails), `lint` (starlark's linter), `types` (the typechecker
//! against the flow API), `workspace` (static SlopWorld rules here; live ones through
//! [`WorkspaceChecks`]) and `test` (the flow's `NAME_test.star`). Any `error` makes the flow
//! invalid, and an invalid flow cannot be turned on or dry-run. Checking is pure: it reads only
//! the texts it is given.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use starlark::analysis::{AstModuleLint, EvalSeverity};
use starlark::codemap::{FileSpan, ResolvedSpan};
use starlark::syntax::AstModule;
use starlark::syntax::ast::{ArgumentP, AstExpr, AstLiteral, ExprP};
use starlark::typing::{AstModuleTypecheck, Interface};

use super::evaluate::{Limits, Sources, check_load_path, declare, flow_globals};
use super::testing::{TestFileError, TestResult, run_tests};
use super::{CHECK_TEST_DEADLINE, MAX_VALUE_DEPTH};
use crate::config::timer_trigger::{Calendar, duration};
use crate::digest::sha256_hex;
use crate::flows::api::call::RETURN;
use crate::flows::api::decl::{FlowDecl, ParamSpec, TriggerSpec};
use crate::flows::api::dialect;
use crate::shared::wire::FlowDiagram;

// ── Diagnostics ────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Severity {
    /// Blocks enabling the flow.
    Error,
    Warning,
}

impl Severity {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Stage {
    Syntax,
    Lint,
    Types,
    Workspace,
    Test,
}

impl Stage {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Stage::Syntax => "syntax",
            Stage::Lint => "lint",
            Stage::Types => "types",
            Stage::Workspace => "workspace",
            Stage::Test => "test",
        }
    }
}

/// A 1-based source range; 0 where unknown (a diagnostic about the whole file).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Range {
    pub(crate) line: u32,
    pub(crate) column: u32,
    pub(crate) end_line: u32,
    pub(crate) end_column: u32,
}

impl Range {
    fn of(span: ResolvedSpan) -> Self {
        let one = |n: usize| u32::try_from(n.saturating_add(1)).unwrap_or(u32::MAX);
        Self {
            line: one(span.begin.line),
            column: one(span.begin.column),
            end_line: one(span.end.line),
            end_column: one(span.end.column),
        }
    }

    fn line(line: Option<u32>) -> Self {
        let line = line.unwrap_or(0);
        Self {
            line,
            column: u32::from(line > 0),
            end_line: line,
            end_column: u32::from(line > 0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Diagnostic {
    pub(crate) severity: Severity,
    pub(crate) stage: Stage,
    pub(crate) message: String,
    pub(crate) range: Range,
    /// Lint or check name (`unused-variable`, `wait-without-timeout`).
    pub(crate) code: String,
    /// The file: `deliver.star`, `lib.star` or `deliver_test.star`.
    pub(crate) path: String,
}

impl Diagnostic {
    pub(crate) fn new(
        severity: Severity,
        stage: Stage,
        code: &str,
        path: &str,
        range: Range,
        message: String,
    ) -> Self {
        Self {
            severity,
            stage,
            message,
            range,
            code: code.to_owned(),
            path: path.to_owned(),
        }
    }

    fn of_error(stage: Stage, code: &str, path: &str, error: &starlark::Error) -> Self {
        let (path, range) = match error.span() {
            Some(span) => (span.filename().to_owned(), Range::of(span.resolve_span())),
            None => (path.to_owned(), Range::default()),
        };
        Self::new(
            Severity::Error,
            stage,
            code,
            &path,
            range,
            error.without_diagnostic().to_string(),
        )
    }
}

// ── Request and report ─────────────────────────────────────────────────

/// What to check: the flow's text under its path, its tests, and the other files of the
/// project's flow directory it may `load()`.
#[derive(Clone, Debug)]
pub(crate) struct CheckRequest<'a> {
    /// `deliver.star`.
    pub(crate) path: &'a str,
    pub(crate) text: &'a str,
    /// `deliver_test.star`'s text, when the flow has tests.
    pub(crate) test_text: Option<&'a str>,
    pub(crate) run_tests: bool,
    /// Other flow files by path, for `load()`; the flow's own path is overridden by `text`.
    pub(crate) others: &'a Sources,
}

/// The declaration in readable form, and whether the flow passed every check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Summary {
    /// `flow(name=...)`; empty when the top level did not declare one.
    pub(crate) title: String,
    pub(crate) description: String,
    pub(crate) triggers: Vec<TriggerSummary>,
    pub(crate) inputs: Vec<(String, ParamSpec)>,
    pub(crate) key: Option<String>,
    /// No `error` diagnostics.
    pub(crate) valid: bool,
    /// sha256 of the checked text.
    pub(crate) hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TriggerSummary {
    /// `start`, `schedule` or `event`.
    pub(crate) kind: String,
    /// `card.moved(to="review")`, `schedule(every="1h")`, `start()`.
    pub(crate) summary: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CheckReport {
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) tests: Vec<TestResult>,
    pub(crate) summary: Summary,
    /// The checked text's diagram with the functions it loads, drawn with the check (in its child, for the daemon): empty
    /// when the text does not parse or the child stopped. The daemon never parses flow text.
    #[serde(default)]
    pub(crate) diagram: FlowDiagram,
}

/// Live checks against workspace configuration: unknown template, agent, column or Library
/// prompt. Implemented by the flow service
/// (wave 2), which knows the project; checking alone uses [`NoWorkspaceChecks`].
pub(crate) trait WorkspaceChecks {
    fn check(&self, flow: &FlowFacts) -> Vec<Diagnostic>;
}

/// No live checks.
pub(crate) struct NoWorkspaceChecks;

impl WorkspaceChecks for NoWorkspaceChecks {
    fn check(&self, _flow: &FlowFacts) -> Vec<Diagnostic> {
        Vec::new()
    }
}

/// What the static pass learned about a flow, for the live checks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct FlowFacts {
    pub(crate) path: String,
    pub(crate) declaration: Option<FlowDecl>,
    pub(crate) calls: Vec<CallSite>,
}

/// One call expression in the flow: the dotted callee (`worker.spawn`, `host.run`, `wt.rebase`)
/// and its literal arguments (`None` where an argument is not a literal).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct CallSite {
    /// The file the call is in: the flow's own or one it loads.
    pub(crate) path: String,
    pub(crate) callee: String,
    pub(crate) positional: Vec<Option<Json>>,
    pub(crate) keywords: Vec<(String, Option<Json>)>,
    pub(crate) range: Range,
}

impl CallSite {
    pub(crate) fn keyword(&self, name: &str) -> Option<&Option<Json>> {
        self.keywords
            .iter()
            .find(|(keyword, _)| keyword == name)
            .map(|(_, value)| value)
    }

    /// The last segment of the callee: `rebase` for `wt.rebase`.
    fn method(&self) -> &str {
        self.callee.rsplit('.').next().unwrap_or(&self.callee)
    }
}

// ── Pipeline ───────────────────────────────────────────────────────────

/// The whole pipeline in this process. The daemon never calls it on user text: it runs
/// [`check_text`] and the tests in `flows-eval` children (`super::isolate`) and only
/// [`finish_check`] itself.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the daemon checks in children (`isolate::check_isolated`)"
    )
)]
pub(crate) fn check(request: &CheckRequest, workspace: &dyn WorkspaceChecks) -> CheckReport {
    let checked = check_text(request.path, request.text, request.others);
    let tests = match (request.run_tests, request.test_text, &checked.facts) {
        (true, Some(test_text), Some(_)) => {
            let mut sources = request.others.clone();
            sources.insert(request.path.to_owned(), request.text.to_owned());
            Some(run_tests(
                &sources,
                request.path,
                &test_path(request.path),
                test_text,
                test_limits(),
            ))
        }
        _ => None,
    };
    finish_check(request.path, checked, tests, workspace)
}

/// The stages that evaluate nothing but the flow's own top level: syntax, lint, types and the
/// static workspace checks. What the live checks need comes back in `facts`, which is `None`
/// when the text does not parse (and no later stage, tests included, runs).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CheckedText {
    /// No tests yet; `summary.valid` is settled by [`finish_check`].
    pub(crate) report: CheckReport,
    pub(crate) facts: Option<FlowFacts>,
}

pub(crate) fn check_text(path: &str, text: &str, others: &Sources) -> CheckedText {
    let mut sources = others.clone();
    sources.insert(path.to_owned(), text.to_owned());
    let mut diagnostics = Vec::new();

    // Stage: syntax. Nothing else can run on a file that does not parse.
    let facts = syntax(path, text, &mut diagnostics).map(|ast| {
        lint(&ast, path, &mut diagnostics);
        types(path, text, &sources, &mut diagnostics);
        let calls = flow_call_sites(&ast, &sources);
        let declared = declare(&sources, path, Limits::default());
        workspace_static(path, &declared, &calls, &mut diagnostics);
        FlowFacts {
            path: path.to_owned(),
            declaration: declared.declaration,
            calls,
        }
    });
    let declaration = facts.as_ref().and_then(|facts| facts.declaration.as_ref());
    CheckedText {
        report: CheckReport {
            diagnostics,
            tests: Vec::new(),
            summary: summary(declaration, false, text),
            diagram: crate::flows::diagram::diagram(path, &sources),
        },
        facts,
    }
}

/// The parent's part: the live workspace checks, the tests' results (run elsewhere), and
/// `valid`.
pub(crate) fn finish_check(
    path: &str,
    checked: CheckedText,
    tests: Option<Result<Vec<TestResult>, TestFileError>>,
    workspace: &dyn WorkspaceChecks,
) -> CheckReport {
    let CheckedText { mut report, facts } = checked;
    if let Some(facts) = &facts {
        report.diagnostics.extend(workspace.check(facts));
    }
    if let Some(tests) = tests {
        report.tests = test_diagnostics(path, tests, &mut report.diagnostics);
    }
    report.summary.valid = !report
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error);
    report
}

/// Bounds of a check's tests: one operation budget for the file and a wall-clock deadline
/// that ends them (with a message per test) before the child's kill deadline.
pub(crate) fn test_limits() -> Limits {
    Limits {
        deadline: Some(Instant::now() + CHECK_TEST_DEADLINE),
        ..Limits::default()
    }
}

/// `deliver.star` → `deliver_test.star`.
pub(crate) fn test_path(path: &str) -> String {
    let stem = path.strip_suffix(".star").unwrap_or(path);
    format!("{stem}_test.star")
}

fn syntax(path: &str, text: &str, out: &mut Vec<Diagnostic>) -> Option<AstModule> {
    match AstModule::parse(path, text.to_owned(), &dialect()) {
        Ok(ast) => Some(ast),
        Err(error) => {
            out.push(Diagnostic::of_error(Stage::Syntax, "syntax", path, &error));
            None
        }
    }
}

fn lint(ast: &AstModule, path: &str, out: &mut Vec<Diagnostic>) {
    let names: HashSet<String> = flow_globals()
        .names()
        .map(|name| name.as_str().to_owned())
        .collect();
    for lint in ast.lint(Some(&names)) {
        let severity = match lint.severity {
            EvalSeverity::Error => Severity::Error,
            EvalSeverity::Warning | EvalSeverity::Advice => Severity::Warning,
            // starlark ships the unused-name lints disabled; flows want them (as warnings).
            EvalSeverity::Disabled if lint.short_name.starts_with("unused-") => Severity::Warning,
            EvalSeverity::Disabled => continue,
        };
        out.push(Diagnostic::new(
            severity,
            Stage::Lint,
            &lint.short_name,
            path,
            Range::of(lint.location.resolve_span()),
            lint.problem,
        ));
    }
}

/// Typechecks the flow against the API, and each file it loads first (their errors carry their
/// own path), so loaded names have types.
fn types(path: &str, text: &str, sources: &Sources, out: &mut Vec<Diagnostic>) {
    let mut files = Typechecked::default();
    typecheck_file(path, text, sources, &mut files, out);
}

/// Files typechecked so far in one check.
#[derive(Default)]
struct Typechecked {
    interfaces: HashMap<String, Interface>,
    /// Loaded files that do not parse, reported once each.
    broken: HashSet<String>,
    /// Files being checked, outermost first, to report load cycles.
    visiting: Vec<String>,
}

fn typecheck_file(
    path: &str,
    text: &str,
    sources: &Sources,
    files: &mut Typechecked,
    out: &mut Vec<Diagnostic>,
) -> Option<Interface> {
    let ast = match AstModule::parse(path, text.to_owned(), &dialect()) {
        Ok(ast) => ast,
        // The flow's own file passed the syntax stage; this is a loaded file, reported in
        // its own path so the editor can mark the helper.
        Err(error) => {
            if files.broken.insert(path.to_owned()) {
                out.push(Diagnostic::of_error(Stage::Syntax, "syntax", path, &error));
            }
            return None;
        }
    };
    files.visiting.push(path.to_owned());
    let mut loads = HashMap::new();
    for load in ast.loads() {
        let module = load.module_id.to_owned();
        let range = Range::of(load.span.resolve_span());
        let problem = match check_load_path(&module) {
            Err(error) => Some(error.to_string()),
            Ok(()) if files.visiting.contains(&module) => {
                Some(format!("load cycle through `{module}`"))
            }
            Ok(()) => None,
        };
        if let Some(problem) = problem {
            out.push(Diagnostic::new(
                Severity::Error,
                Stage::Types,
                "load",
                path,
                range,
                problem,
            ));
            continue;
        }
        if let Some(interface) = files.interfaces.get(&module) {
            loads.insert(module, interface.clone());
            continue;
        }
        let Some(loaded) = sources.get(&module) else {
            out.push(Diagnostic::new(
                Severity::Error,
                Stage::Types,
                "load",
                path,
                range,
                format!("load: `{module}` does not exist in this project"),
            ));
            continue;
        };
        if let Some(interface) = typecheck_file(&module, loaded, sources, files, out) {
            files.interfaces.insert(module.clone(), interface.clone());
            loads.insert(module, interface);
        }
    }
    files.visiting.pop();
    let (errors, _, interface, _) = ast.typecheck(flow_globals(), &loads);
    out.extend(
        errors
            .iter()
            .map(|error| Diagnostic::of_error(Stage::Types, "type", path, error)),
    );
    Some(interface)
}

#[cfg(test)]
fn test_stage(
    path: &str,
    test_text: &str,
    sources: &Sources,
    limits: Limits,
    out: &mut Vec<Diagnostic>,
) -> Vec<TestResult> {
    let result = run_tests(sources, path, &test_path(path), test_text, limits);
    test_diagnostics(path, result, out)
}

/// A diagnostic per failed test, or one for a test file that could not run.
fn test_diagnostics(
    path: &str,
    result: Result<Vec<TestResult>, TestFileError>,
    out: &mut Vec<Diagnostic>,
) -> Vec<TestResult> {
    let test_path = test_path(path);
    match result {
        Ok(results) => {
            for result in results.iter().filter(|result| !result.passed) {
                out.push(Diagnostic::new(
                    Severity::Error,
                    Stage::Test,
                    "test-failed",
                    &test_path,
                    Range::line(result.line),
                    format!("{}: {}", result.name, result.message),
                ));
            }
            results
        }
        Err(error) => {
            out.push(Diagnostic::new(
                Severity::Error,
                Stage::Test,
                "test-file",
                &test_path,
                Range::line(error.line),
                error.message,
            ));
            Vec::new()
        }
    }
}

// ── Static workspace checks ────────────────────────────────────────────

/// Calls that wait, by callee (`wait=True` only where the flag makes them wait). Methods are
/// matched by name: only flow values (`Task`, `Worker`, `Run`) have `wait` and `result`.
fn waits(site: &CallSite) -> bool {
    match site.callee.as_str() {
        "task.send" | "task.followup" | "worker.spawn" => {
            matches!(site.keyword("wait"), Some(Some(Json::Bool(true))))
        }
        "card.wait_column" | "task.wait_finished" | "checks.run" | "wait_any" | "wait_all"
        | "wait_event" => true,
        callee => callee.contains('.') && matches!(site.method(), "wait" | "result"),
    }
}

/// Calls that take `on_timeout=`; elsewhere the name is a template variable or a type error.
fn on_timeout(site: &CallSite) -> bool {
    match site.callee.as_str() {
        "task.send" | "task.followup" | "task.wait_finished" | "worker.spawn" | "wait_all" => true,
        callee => callee.contains('.') && site.method() == "wait",
    }
}

/// Literal arguments of API parameters that are durations, checked with Timers' parser. Other
/// keywords are not durations even when named alike (`prompt("p", deadline="Friday")` is a
/// template variable).
fn durations(site: &CallSite) -> Vec<&Json> {
    let keyword = match site.callee.as_str() {
        "wait_any" | "wait_all" | "wait_event" | "card.wait_column" | "task.send"
        | "task.followup" | "task.wait_finished" | "worker.spawn" | "checks.run" | "host.run" => {
            "timeout"
        }
        "ask.host" => "deadline",
        "limits" => "wall_time",
        "schedule" => "every",
        "sleep" => "duration",
        callee if callee.contains('.') && matches!(site.method(), "wait" | "result") => "timeout",
        _ => return Vec::new(),
    };
    let mut values: Vec<&Json> = site
        .keywords
        .iter()
        .filter(|(name, _)| name == keyword)
        .filter_map(|(_, value)| value.as_ref())
        .collect();
    if site.callee == "sleep"
        && let Some(Some(value)) = site.positional.first()
    {
        values.push(value);
    }
    values
}

fn workspace_static(
    path: &str,
    declared: &super::evaluate::Declared,
    calls: &[CallSite],
    out: &mut Vec<Diagnostic>,
) {
    let mut push = |severity, code: &str, range, message: String| {
        out.push(Diagnostic::new(
            severity,
            Stage::Workspace,
            code,
            path,
            range,
            message,
        ));
    };
    declaration_rules(declared, calls, &mut push);
    // Calls in loaded files are checked against the flow's declaration and keep their path.
    let mut push = |site: &CallSite, severity, code: &str, message: String| {
        out.push(Diagnostic::new(
            severity,
            Stage::Workspace,
            code,
            &site.path,
            site.range,
            message,
        ));
    };
    let allowed = declared
        .declaration
        .as_ref()
        .map(|decl| decl.limits.host_commands.as_slice())
        .unwrap_or_default();
    for site in calls {
        call_rules(site, allowed, &mut |severity, code, message| {
            push(site, severity, code, message);
        });
    }
}

/// The declaration itself: it ran, its key is an input, `main` takes the inputs.
fn declaration_rules(
    declared: &super::evaluate::Declared,
    calls: &[CallSite],
    push: &mut impl FnMut(Severity, &str, Range, String),
) {
    if let Some((call, line)) = &declared.top_level_call {
        push(
            Severity::Error,
            "top-level-call",
            Range::line(*line),
            format!(
                "{} runs at the top level; call the flow API from main and its functions",
                call.name
            ),
        );
    } else if let Some((message, line)) = &declared.failure {
        push(
            Severity::Error,
            "declaration",
            Range::line(*line),
            message.clone(),
        );
    }
    let decl = declared.declaration.as_ref();
    if let Some(decl) = decl {
        if let Some(key) = &decl.key
            && !decl.inputs.iter().any(|(name, _)| name == key)
        {
            push(
                Severity::Error,
                "unknown-key",
                flow_range(calls),
                format!("key `{key}` is not one of the flow's inputs"),
            );
        }
        if decl.key.is_none() && decl.triggers.contains(&TriggerSpec::Start) {
            push(
                Severity::Warning,
                "start-without-key",
                flow_range(calls),
                "an explicitly started flow without key= may run twice on the same subject"
                    .to_owned(),
            );
        }
        schedule_rules(decl, calls, push);
        if let Some(kind) = &declared.main_not_function {
            push(
                Severity::Error,
                "main-not-function",
                flow_range(calls),
                format!("flow(main=...) must be a function, not {kind}"),
            );
        }
        if declared.main_accepts_inputs == Some(false) {
            let names: Vec<&str> = decl.inputs.iter().map(|(name, _)| name.as_str()).collect();
            push(
                Severity::Error,
                "main-parameters",
                flow_range(calls),
                format!(
                    "main cannot take the declared inputs by name: {} (and `event`, when main has that parameter)",
                    names.join(", ")
                ),
            );
        }
    }
}

/// The evaluated `schedule()` triggers, through the parser the engine fires them with: a
/// calendar or time zone it cannot read, or a schedule with neither `at` nor `every`, would
/// never fire. A literal `every` is already a `duration` diagnostic at its call.
fn schedule_rules(
    decl: &FlowDecl,
    calls: &[CallSite],
    push: &mut impl FnMut(Severity, &str, Range, String),
) {
    let literal_every: Vec<&str> = calls
        .iter()
        .filter(|site| site.callee == "schedule")
        .filter_map(|site| match site.keyword("every") {
            Some(Some(Json::String(text))) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let range = calls
        .iter()
        .find(|site| site.callee == "schedule")
        .map_or_else(|| flow_range(calls), |site| site.range);
    for trigger in &decl.triggers {
        let TriggerSpec::Schedule {
            at,
            every,
            timezone,
        } = trigger
        else {
            continue;
        };
        let mut error = |message: String| push(Severity::Error, "schedule", range, message);
        let zone = timezone.as_deref().filter(|zone| !zone.is_empty());
        if let Some(zone) = zone
            && let Err(failure) = jiff::tz::TimeZone::get(zone)
        {
            error(format!(
                "schedule(timezone={zone:?}) is not a time zone: {failure}"
            ));
        }
        if let Some(at) = at {
            // The zone was checked above; a valid stand-in checks the calendar alone.
            let zone = zone
                .filter(|zone| jiff::tz::TimeZone::get(zone).is_ok())
                .unwrap_or("UTC");
            if let Err(failure) = Calendar::parse(at, zone) {
                error(format!(
                    "schedule(at={at:?}) is not a calendar: {failure:#}"
                ));
            }
        }
        if let Some(every) = every
            && !literal_every.contains(&every.as_str())
            && let Err(failure) = duration(every)
        {
            error(format!(
                "schedule(every={every:?}) is not a duration: {failure:#}"
            ));
        }
        if at.is_none() && every.is_none() {
            error("schedule() needs at= or every=; it would never fire".to_owned());
        }
    }
}

/// Rules for one call site.
fn call_rules(site: &CallSite, allowed: &[String], push: &mut impl FnMut(Severity, &str, String)) {
    // A non-literal timeout (`timeout=limit`) counts as given; only an omitted or None one warns.
    if waits(site) && matches!(site.keyword("timeout"), None | Some(Some(Json::Null))) {
        push(
            Severity::Warning,
            "wait-without-timeout",
            format!(
                "{} waits without timeout=; the run may wait until its wall time",
                site.callee
            ),
        );
    }
    if on_timeout(site)
        && let Some(Some(value)) = site.keyword("on_timeout")
        && !value.is_null()
        && value.as_str() != Some(RETURN)
    {
        push(
            Severity::Error,
            "on-timeout",
            format!(
                "{}: on_timeout must be \"{RETURN}\"; without it a timeout fails the run",
                site.callee
            ),
        );
    }
    if site.callee == "ask.host" && open_question_without_comment(site) {
        push(
            Severity::Error,
            "ask-without-answer",
            "ask.host without choices is an open question: give choices= or comment=\"required\""
                .to_owned(),
        );
    }
    if site.callee == "ask.host" && choices_with_shared_comment(site) {
        push(
            Severity::Error,
            "ask-comment",
            "ask.host with choices takes no comment=: give it on a choice, choice(\"...\", comment=\"optional\")"
                .to_owned(),
        );
    }
    if site.callee == "host.run" {
        host_run(site, allowed, push);
    }
    for value in durations(site) {
        if let Some(text) = value.as_str()
            && let Err(error) = duration(text)
        {
            push(
                Severity::Error,
                "duration",
                format!("{}: `{text}` is not a duration: {error}", site.callee),
            );
        }
    }
}

fn open_question_without_comment(site: &CallSite) -> bool {
    let no_choices = match site.keyword("choices") {
        None | Some(Some(Json::Null)) => true,
        Some(Some(Json::Object(choices))) => choices.is_empty(),
        Some(_) => false,
    };
    let no_comment = match site.keyword("comment") {
        None => true,
        Some(Some(Json::String(comment))) => comment == "none",
        Some(_) => false,
    };
    no_choices && no_comment
}

/// Literal choices beside a call-wide comment rule; computed ones are refused when the call runs.
fn choices_with_shared_comment(site: &CallSite) -> bool {
    let choices =
        matches!(site.keyword("choices"), Some(Some(Json::Object(choices))) if !choices.is_empty());
    let comment =
        matches!(site.keyword("comment"), Some(Some(Json::String(comment))) if comment != "none");
    choices && comment
}

fn host_run(site: &CallSite, allowed: &[String], push: &mut impl FnMut(Severity, &str, String)) {
    if allowed.is_empty() {
        push(
            Severity::Error,
            "host-command",
            "host.run needs the command in limits(host_commands=[...]) on flow()".to_owned(),
        );
        return;
    }
    // The command comes positionally or as `command=`.
    let command = match site.positional.first() {
        Some(command) => Some(command),
        None => site.keyword("command"),
    };
    if let Some(Some(Json::String(command))) = command
        && !allowed.iter().any(|allowed| allowed == command)
    {
        push(
            Severity::Error,
            "host-command",
            format!("host.run(\"{command}\") is not in limits(host_commands=...)"),
        );
    }
}

/// Where declaration diagnostics point: the `flow(...)` call, else the file.
fn flow_range(calls: &[CallSite]) -> Range {
    calls
        .iter()
        .find(|site| site.callee == "flow")
        .map_or_else(Range::default, |site| site.range)
}

// ── Call sites ─────────────────────────────────────────────────────────

/// Call sites of the flow and of every file it loads, transitively, each file once: a helper
/// in a loaded file runs with the flow's declaration and permissions.
fn flow_call_sites(ast: &AstModule, sources: &Sources) -> Vec<CallSite> {
    let mut sites = call_sites(ast);
    let mut seen: HashSet<String> = HashSet::new();
    let mut pending: Vec<String> = ast
        .loads()
        .iter()
        .map(|load| load.module_id.to_owned())
        .collect();
    while let Some(path) = pending.pop() {
        if !seen.insert(path.clone()) || check_load_path(&path).is_err() {
            continue;
        }
        // Missing or broken files are reported by the types stage.
        let Some(loaded) = sources
            .get(&path)
            .and_then(|text| AstModule::parse(&path, text.clone(), &dialect()).ok())
        else {
            continue;
        };
        pending.extend(loaded.loads().iter().map(|load| load.module_id.to_owned()));
        sites.extend(call_sites(&loaded));
    }
    sites
}

/// Every call expression of the module, in source order.
pub(crate) fn call_sites(ast: &AstModule) -> Vec<CallSite> {
    let mut sites = Vec::new();
    ast.statement()
        .visit_expr(|expr| collect(ast, expr, &mut sites));
    sites.sort_by_key(|site| (site.range.line, site.range.column));
    sites
}

fn collect(ast: &AstModule, expr: &AstExpr, sites: &mut Vec<CallSite>) {
    if let ExprP::Call(callee, args) = &expr.node
        && let Some(callee) = dotted(callee)
    {
        let mut positional = Vec::new();
        let mut keywords = Vec::new();
        for arg in &args.args {
            match &arg.node {
                ArgumentP::Positional(value) => positional.push(literal(value, 0)),
                ArgumentP::Named(name, value) => {
                    keywords.push((name.node.clone(), literal(value, 0)));
                }
                ArgumentP::Args(_) | ArgumentP::KwArgs(_) => {}
            }
        }
        let span: FileSpan = ast.file_span(expr.span);
        sites.push(CallSite {
            path: span.filename().to_owned(),
            callee,
            positional,
            keywords,
            range: Range::of(span.resolve_span()),
        });
    }
    expr.visit_expr(|child| collect(ast, child, sites));
}

/// `a.b.c` as text; `None` for other callees (`f()()`, `x[0]()`).
fn dotted(expr: &AstExpr) -> Option<String> {
    match &expr.node {
        ExprP::Identifier(ident) => Some(ident.node.ident.clone()),
        ExprP::Dot(object, name) => Some(format!("{}.{}", dotted(object)?, name.node)),
        // Calls on results (`worker.spawn(...).result()`) keep the method name.
        ExprP::Call(callee, _) => Some(format!("{}()", dotted(callee)?)),
        _ => None,
    }
}

/// A literal argument as JSON: strings, numbers, `True`/`False`/`None`, and lists, tuples and
/// dicts of literals.
/// A literal argument as JSON; `None` for anything else, a literal nested deeper than
/// [`MAX_VALUE_DEPTH`] included (it is refused when the flow runs, and the facts stay small
/// enough to decode).
fn literal(expr: &AstExpr, depth: usize) -> Option<Json> {
    let inner = depth.saturating_add(1);
    let nested = matches!(expr.node, ExprP::List(_) | ExprP::Tuple(_) | ExprP::Dict(_));
    if nested && inner > MAX_VALUE_DEPTH {
        return None;
    }
    match &expr.node {
        ExprP::Literal(AstLiteral::String(text)) => Some(Json::String(text.node.clone())),
        ExprP::Literal(AstLiteral::Int(int)) => {
            int.node.to_string().parse::<i64>().ok().map(Json::from)
        }
        ExprP::Identifier(ident) => match ident.node.ident.as_str() {
            "True" => Some(Json::Bool(true)),
            "False" => Some(Json::Bool(false)),
            "None" => Some(Json::Null),
            _ => None,
        },
        ExprP::List(items) | ExprP::Tuple(items) => items
            .iter()
            .map(|item| literal(item, inner))
            .collect::<Option<Vec<_>>>()
            .map(Json::Array),
        ExprP::Dict(pairs) => {
            let mut map = serde_json::Map::new();
            for (key, value) in pairs {
                let Some(Json::String(key)) = literal(key, inner) else {
                    return None;
                };
                // A dict value that is not a literal (`choice(...)`) still counts as present.
                map.insert(key, literal(value, inner).unwrap_or(Json::Null));
            }
            Some(Json::Object(map))
        }
        _ => None,
    }
}

// ── Summary ────────────────────────────────────────────────────────────

fn summary(decl: Option<&FlowDecl>, valid: bool, text: &str) -> Summary {
    Summary {
        title: decl.map(|decl| decl.name.clone()).unwrap_or_default(),
        description: decl
            .map(|decl| decl.description.clone())
            .unwrap_or_default(),
        triggers: decl
            .map(|decl| decl.triggers.iter().map(trigger_summary).collect())
            .unwrap_or_default(),
        inputs: decl.map(|decl| decl.inputs.clone()).unwrap_or_default(),
        key: decl.and_then(|decl| decl.key.clone()),
        valid,
        hash: sha256_hex(text),
    }
}

/// A trigger as the user would write it: `card.moved(to="review")`.
pub(crate) fn trigger_summary(trigger: &TriggerSpec) -> TriggerSummary {
    let (kind, summary) = match trigger {
        TriggerSpec::Start => ("start", "start()".to_owned()),
        TriggerSpec::Schedule {
            at,
            every,
            timezone,
        } => {
            let args: BTreeMap<&str, Json> = [("at", at), ("every", every), ("timezone", timezone)]
                .into_iter()
                .filter_map(|(name, value)| Some((name, Json::String(value.clone()?))))
                .collect();
            ("schedule", format!("schedule({})", arguments(&args)))
        }
        TriggerSpec::Event { kind, filter } => {
            let args: BTreeMap<&str, Json> = filter
                .iter()
                .map(|(name, value)| (name.as_str(), value.clone()))
                .collect();
            ("event", format!("{kind}({})", arguments(&args)))
        }
    };
    TriggerSummary {
        kind: kind.to_owned(),
        summary,
    }
}

fn arguments(args: &BTreeMap<&str, Json>) -> String {
    args.iter()
        .map(|(name, value)| format!("{name}={}", starlark_repr(value)))
        .collect::<Vec<_>>()
        .join(", ")
}

/// JSON as Starlark source: `True`, `None`, `"text"`, `[1, 2]`.
fn starlark_repr(value: &Json) -> String {
    match value {
        Json::Null => "None".to_owned(),
        Json::Bool(true) => "True".to_owned(),
        Json::Bool(false) => "False".to_owned(),
        Json::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(starlark_repr)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Json::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, value)| format!(
                    "{}: {}",
                    Json::String(key.clone()),
                    starlark_repr(value)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Json::Number(_) | Json::String(_) => value.to_string(),
    }
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
