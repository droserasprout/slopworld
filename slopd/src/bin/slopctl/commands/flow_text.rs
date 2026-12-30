//! Human-readable text for flows, check replies, dry runs and runs. `flow` owns the requests
//! and `--json`, which prints the daemon's reply unchanged; this module only formats the
//! typed wire values.

use super::super::format::{age, one_line, relative};
use super::flow_inputs::{describe_default, describe_kind};
use crate::shared::wire::{
    FlowCallView, FlowCheckReply, FlowDiagnostic, FlowDryRunReply, FlowInput, FlowLink, FlowSource,
    FlowSummary, FlowTemplate, RunDetail, RunSummary,
};

/// Arguments and results longer than this are cut in timelines; `--json` has them whole.
const VALUE_LIMIT: usize = 160;

/// Text built line by line. Each line is escaped as one line ([`one_line`]): fields come
/// from agents and flows, and must not erase, recolor or add lines the reader takes for
/// the CLI's own. Multi-line fields are pushed a line at a time.
#[derive(Default)]
pub(super) struct Lines(String);

impl Lines {
    pub(super) fn line(&mut self, text: impl AsRef<str>) {
        self.0.push_str(&one_line(text.as_ref()));
        self.0.push('\n');
    }

    pub(super) fn text(self) -> String {
        self.0.trim_end().to_owned()
    }
}

/// `deliver (Deliver)` when the declared title differs from the name.
fn title(summary: &FlowSummary) -> String {
    if summary.title.is_empty() || summary.title == summary.name {
        summary.name.clone()
    } else {
        format!("{} ({})", summary.name, summary.title)
    }
}

/// `pending approval`, `approved`; nothing when approval is not required.
fn approval(summary: &FlowSummary) -> &str {
    match summary.approval.as_str() {
        "pending" => "  approval pending",
        "approved" => "  approved",
        _ => "",
    }
}

/// One line per template: its name, then its description's first line.
pub(super) fn templates(templates: &[FlowTemplate]) -> String {
    if templates.is_empty() {
        return "No flow templates.".into();
    }
    let mut out = Lines::default();
    for template in templates {
        out.line(&template.name);
        if !template.description.is_empty() {
            out.line(format!("  {}", first_line(&template.description)));
        }
    }
    out.line("Create one with `slopctl flow new NAME --template TEMPLATE`.");
    out.text()
}

/// A project as the user knows it; its ID when the daemon knows no name (it is gone).
pub(super) fn project<'a>(name: &'a str, id: &'a str) -> &'a str {
    if name.is_empty() { id } else { name }
}

/// One line per flow: project, name, mode, approval, validity and live runs.
pub(super) fn flow_list(flows: &[FlowSummary]) -> String {
    if flows.is_empty() {
        return "No flows.".into();
    }
    let mut out = Lines::default();
    for flow in flows {
        let invalid = if flow.valid { "" } else { "  invalid" };
        let live = match (flow.live_runs, flow.needs_you) {
            (0, _) => String::new(),
            (live, 0) => format!("  {live} live"),
            (live, needs) => format!("  {live} live, {needs} need you"),
        };
        out.line(format!(
            "{}/{}  {:<7}{}{invalid}{live}",
            project(&flow.project_name, &flow.project),
            title(flow),
            flow.mode,
            approval(flow)
        ));
        if !flow.description.is_empty() {
            out.line(format!("  {}", first_line(&flow.description)));
        }
    }
    out.text()
}

pub(super) fn flow_source(source: &FlowSource) -> String {
    let mut out = Lines::default();
    if let Some(summary) = &source.summary {
        summary_lines(&mut out, summary);
    }
    if !source.diagnostics.is_empty() {
        out.line("diagnostics");
        diagnostic_lines(&mut out, &source.diagnostics, "");
    }
    out.text()
}

fn summary_lines(out: &mut Lines, summary: &FlowSummary) {
    out.line(title(summary));
    if !summary.description.is_empty() {
        for line in summary.description.lines() {
            out.line(format!("  {line}"));
        }
    }
    out.line(format!(
        "project   {}",
        project(&summary.project_name, &summary.project)
    ));
    out.line(format!("mode      {}{}", summary.mode, approval(summary)));
    out.line(format!(
        "source    {}",
        if summary.valid {
            "valid"
        } else {
            "invalid (errors block enabling)"
        }
    ));
    if !summary.hash.is_empty() {
        out.line(format!("hash      {}", summary.hash));
    }
    // In full: `flow approve NAME --hash REVIEW` takes it back to name what was reviewed, the
    // source and every file it loads.
    if !summary.review_hash.is_empty() {
        out.line(format!("review    {}", summary.review_hash));
    }
    if let Some(key) = &summary.key {
        out.line(format!("key       {key} (one live run per value)"));
    }
    if summary.live_runs > 0 {
        out.line(format!(
            "runs      {} live, {} need you",
            summary.live_runs, summary.needs_you
        ));
    }
    if !summary.triggers.is_empty() {
        out.line("triggers");
        for trigger in &summary.triggers {
            out.line(format!("  {}", trigger.summary));
        }
    }
    if !summary.inputs.is_empty() {
        out.line("inputs");
        for input in &summary.inputs {
            out.line(input_line(input));
        }
    }
}

/// `  --worktree  worktree, required: the work to deliver`.
pub(super) fn input_line(input: &FlowInput) -> String {
    let mut line = format!(
        "  --{}  {}, {}",
        input.name,
        describe_kind(input),
        describe_default(input)
    );
    if !input.description.is_empty() {
        line.push_str(": ");
        line.push_str(first_line(&input.description));
    }
    line
}

/// `deliver.star:12:5: error: message [types/code]`, the shape compilers and editors read.
fn diagnostic_lines(out: &mut Lines, diagnostics: &[FlowDiagnostic], fallback_path: &str) {
    for diagnostic in diagnostics {
        let path = if diagnostic.path.is_empty() {
            fallback_path
        } else {
            &diagnostic.path
        };
        let at = match (diagnostic.line, diagnostic.column) {
            (0, _) => path.to_owned(),
            (line, 0) => format!("{path}:{line}"),
            (line, column) => format!("{path}:{line}:{column}"),
        };
        let at = if at.is_empty() {
            String::new()
        } else {
            format!("{at}: ")
        };
        let tag = match diagnostic.code.as_str() {
            "" => diagnostic.stage.clone(),
            code => format!("{}/{code}", diagnostic.stage),
        };
        out.line(format!(
            "  {at}{}: {} [{tag}]",
            diagnostic.severity, diagnostic.message
        ));
    }
}

/// The diagnostics besides failed tests, which the reply's test list already carries.
fn own_diagnostics(reply: &FlowCheckReply) -> Vec<FlowDiagnostic> {
    reply
        .diagnostics
        .iter()
        .filter(|diagnostic| !(diagnostic.code == "test-failed" && !reply.tests.is_empty()))
        .cloned()
        .collect()
}

/// Error diagnostics and failed tests, each counted once; either makes `check` and `test`
/// exit 1.
pub(super) fn check_failures(reply: &FlowCheckReply) -> (usize, usize) {
    let errors = own_diagnostics(reply)
        .iter()
        .filter(|diagnostic| diagnostic.severity == "error")
        .count();
    (
        errors,
        reply.tests.iter().filter(|test| !test.passed).count(),
    )
}

pub(super) fn check_reply(reply: &FlowCheckReply, fallback_path: &str) -> String {
    let mut out = Lines::default();
    let diagnostics = own_diagnostics(reply);
    diagnostic_lines(&mut out, &diagnostics, fallback_path);
    for test in &reply.tests {
        if test.passed {
            out.line(format!("  ok      {}", test.name));
        } else {
            let line = if test.line == 0 {
                String::new()
            } else {
                format!(" (line {})", test.line)
            };
            out.line(format!("  FAILED  {}{line}: {}", test.name, test.message));
        }
    }
    let (errors, failed) = check_failures(reply);
    let warnings = diagnostics.len() - errors;
    let mut verdict = format!("{errors} errors, {warnings} warnings");
    if !reply.tests.is_empty() {
        verdict.push_str(&format!(
            "; {} of {} tests passed",
            reply.tests.len() - failed,
            reply.tests.len()
        ));
    }
    out.line(verdict);
    out.text()
}

/// The flow after a save or a settings change, with the save's diagnostics.
pub(super) fn saved(source: &FlowSource, created: bool) -> String {
    let mut out = Lines::default();
    if let Some(summary) = &source.summary {
        out.line(format!(
            "{} {}/{}: mode {}{}{}",
            if created { "Created" } else { "Saved" },
            project(&summary.project_name, &summary.project),
            summary.name,
            summary.mode,
            approval(summary),
            if summary.valid {
                ""
            } else {
                "; invalid, so it cannot be turned on"
            }
        ));
        if !summary.hash.is_empty() {
            out.line(format!("hash      {}", summary.hash));
        }
        if !summary.review_hash.is_empty() {
            out.line(format!("review    {}", summary.review_hash));
        }
    }
    diagnostic_lines(&mut out, &source.diagnostics, "");
    out.text()
}

pub(super) fn settings(summary: &FlowSummary) -> String {
    one_line(&format!(
        "{}/{}: mode {}{}",
        project(&summary.project_name, &summary.project),
        summary.name,
        summary.mode,
        approval(summary)
    ))
}

pub(super) fn dry_run(reply: &FlowDryRunReply) -> String {
    let mut out = Lines::default();
    calls(&mut out, &reply.calls);
    log(&mut out, &reply.log);
    let outcome = match reply.outcome.as_str() {
        "waiting" => "waiting (stopped at the first wait)",
        outcome => outcome,
    };
    if reply.error.is_empty() {
        out.line(format!("outcome  {outcome}"));
    } else {
        out.line(format!("outcome  {outcome}: {}", reply.error));
    }
    out.text()
}

/// One line per call (`#3 task.send  finished  line 12`), then its arguments, its result or
/// error, and the objects it links.
fn calls(out: &mut Lines, calls: &[FlowCallView]) {
    for call in calls {
        let line = if call.line == 0 {
            String::new()
        } else {
            format!(
                "  {}",
                format!("{} line {}", call.path, call.line).trim_start()
            )
        };
        out.line(format!("#{} {}  {}{line}", call.idx, call.name, call.state));
        if !call.args_json.is_empty() && call.args_json != "{}" {
            out.line(format!("    args   {}", cut(&call.args_json)));
        }
        if call.error {
            out.line(format!("    error  {}", cut(&call.outcome_json)));
        } else if !call.outcome_json.is_empty() && call.outcome_json != "null" {
            out.line(format!("    ->     {}", cut(&call.outcome_json)));
        }
        for link in &call.links {
            out.line(format!("    {}", link_text(link)));
        }
    }
}

fn log(out: &mut Lines, log: &[String]) {
    if log.is_empty() {
        return;
    }
    out.line("log");
    for line in log {
        out.line(format!("  {line}"));
    }
}

/// `worktree wt-a (feature x)`.
pub(super) fn link_text(link: &FlowLink) -> String {
    if link.label.is_empty() || link.label == link.id {
        format!("{} {}", link.kind, link.id)
    } else {
        format!("{} {} ({})", link.kind, link.id, link.label)
    }
}

/// `waiting on task 3f2a finished, deadline in 2h`.
/// What the run waits on, without its deadline: a wait may have only a deadline (`sleep`).
fn wait_text(run: &RunSummary) -> Option<String> {
    match (run.waiting_on.as_str(), &run.decision) {
        ("", None) => None,
        ("", Some(decision)) => Some(format!("decision {decision}")),
        (on, Some(decision)) => Some(format!("{on} (decision {decision})")),
        (on, None) => Some(on.to_owned()),
    }
}

/// `deadline in 2h`, shown whether or not the wait has a label.
fn deadline_text(run: &RunSummary) -> Option<String> {
    run.deadline_ms
        .map(|deadline| format!("deadline {}", relative(deadline)))
}

/// One line per run: ID, flow, status, subject, current wait or error, last change.
pub(super) fn run_list(runs: &[RunSummary]) -> String {
    if runs.is_empty() {
        return "No runs.".into();
    }
    let mut out = Lines::default();
    for run in runs {
        let mut line = format!("{}  {}  [{}]", run.id, run.flow, run.status);
        if run.mode == "dry_run" {
            line.push_str(" dry run");
        }
        if let Some(subject) = &run.subject {
            line.push_str(&format!("  {}", link_text(subject)));
        }
        let wait = wait_text(run);
        if let Some(wait) = &wait {
            line.push_str(&format!("  waiting on {wait}"));
        }
        if let Some(deadline) = deadline_text(run) {
            line.push_str(&format!("  {deadline}"));
        }
        if wait.is_none() && !run.error.is_empty() {
            line.push_str(&format!("  {}", first_line(&run.error)));
        }
        line.push_str(&format!("  {}", age(run.updated_ms)));
        out.line(line);
    }
    out.text()
}

pub(super) fn run_summary(run: &RunSummary) -> String {
    let mut out = Lines::default();
    run_head(&mut out, run);
    out.text()
}

fn run_head(out: &mut Lines, run: &RunSummary) {
    out.line(format!(
        "run {}  {}/{}  [{}]{}",
        run.id,
        project(&run.project_name, &run.project),
        run.flow,
        run.status,
        if run.mode == "dry_run" {
            " dry run"
        } else {
            ""
        }
    ));
    if let Some(subject) = &run.subject {
        out.line(format!("subject   {}", link_text(subject)));
    }
    if let Some(key) = &run.key {
        out.line(format!("key       {key}"));
    }
    out.line(format!(
        "started   {}{}",
        age(run.started_ms),
        run.parent
            .as_ref()
            .map(|parent| format!(", child of run {parent}"))
            .unwrap_or_default()
    ));
    if let Some(finished) = run.finished_ms {
        out.line(format!("finished  {}", age(finished)));
    }
    if let Some(wait) = wait_text(run) {
        out.line(format!("waiting   {wait}"));
    }
    if let Some(deadline) = deadline_text(run) {
        out.line(format!("until     {deadline}"));
    }
    if run.status == "needs_you"
        && let Some(decision) = &run.decision
    {
        out.line(format!(
            "answer    slopctl decision show {decision}, then slopctl decision answer {decision} CHOICE"
        ));
    }
    if run.status == "uncertain" {
        out.line(format!(
            "uncertain the last call may or may not have acted: slopctl flow run retry {0} re-executes it, slopctl flow run skip {0} records it as skipped",
            run.id
        ));
    }
    if !run.error.is_empty() {
        out.line(format!("error     {}", run.error));
    }
}

/// The run, its timeline of calls, the log, and what it created.
pub(super) fn run_detail(detail: &RunDetail) -> String {
    let mut out = Lines::default();
    if let Some(run) = &detail.run {
        run_head(&mut out, run);
    }
    if !detail.inputs_json.is_empty() && detail.inputs_json != "{}" {
        out.line(format!("inputs    {}", cut(&detail.inputs_json)));
    }
    if !detail.source_hash.is_empty() {
        let hash: String = detail.source_hash.chars().take(12).collect();
        out.line(format!("source    {hash}"));
    }
    if !detail.calls.is_empty() {
        out.line("timeline");
        calls(&mut out, &detail.calls);
    }
    log(&mut out, &detail.log);
    if !detail.created.is_empty() {
        out.line("created (outlives a cancel)");
        for link in &detail.created {
            out.line(format!("  {}", link_text(link)));
        }
    }
    out.text()
}

fn first_line(text: &str) -> &str {
    text.trim().lines().next().unwrap_or("")
}

fn cut(text: &str) -> String {
    let mut shown: String = text.chars().take(VALUE_LIMIT).collect();
    if shown.len() < text.len() {
        shown.push('…');
    }
    shown.replace('\n', " ")
}

#[cfg(test)]
#[path = "flow_text_tests.rs"]
mod tests;
