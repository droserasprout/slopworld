//! `ask.host` and `notify.host`, the decision half of a cancelled run and the alert of a failed
//! one, through the Inbox:
//! `application::inbox` (notices, cards, pushes) over `flows::decisions` (the decisions
//! table, validation, deadlines, threads). A run asks under its call site's thread
//! ([`thread`]), so a repeated ask of the same step shows the earlier answers; it parks on a
//! `Decision` wait that a check reads back from the store. An ask repeated while its question
//! is still open (a crash before the engine parked it, then Retry) waits on that question.
//!
//! The run's read scope applies to what it asks about, as to `task.get` and `card.get`: a
//! task it may not read or a card on a board it may not read is refused before the Inbox
//! labels it (the Inbox reads for flow runs as for the user).
use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::args::decode;
use super::refs::Subject;
use super::{deadline, nothing, tasks};
use crate::application::Application;
use crate::application::inbox::{Inbox, Viewer, first_line};
use crate::application::notifications::{NotificationDraft, NotificationKind};
use crate::config::BoardAccess;
use crate::flows::api::call::Call;
use crate::flows::api::values;
use crate::flows::decisions::{
    AnsweredBy, AskRequest, Decision, MAX_ABOUT, RefKind, Reference, validate_items,
};
use crate::flows::engine::host::FailedRun;
use crate::flows::events::Actor;
use crate::flows::exec::{Checked, Executed, RunContext};
use crate::flows::store::{
    CommentRule, DecisionChoice, DecisionItem, DecisionState, Outcome, WaitSpec,
};

/// Characters of a notice's text in its title.
const NOTICE_TITLE_CHARS: usize = 120;

/// Characters of a failed run's error in its alert; the run's page has all of it.
const FAILURE_CHARS: usize = 300;

pub(super) async fn execute(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    match call.name.as_str() {
        "ask.host" => ask(app, ctx, call).await,
        "notify.host" => notify(app, ctx, call).await,
        _ => Err(anyhow!("unknown call {}", call.name)),
    }
}

#[derive(Deserialize)]
struct ChoiceArgs {
    key: String,
    label: String,
    #[serde(default)]
    comment: Option<String>,
}

#[derive(Deserialize)]
struct ItemArgs {
    key: String,
    label: String,
    #[serde(default)]
    description: String,
    #[serde(default = "ticked")]
    checked: bool,
    #[serde(default)]
    input: Option<String>,
}

fn ticked() -> bool {
    true
}

#[derive(Deserialize)]
struct AskArgs {
    text: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    about: Json,
    #[serde(default)]
    choices: Vec<ChoiceArgs>,
    #[serde(default)]
    items: Vec<ItemArgs>,
    #[serde(default)]
    comment: Option<String>,
    #[serde(default)]
    deadline: Option<String>,
    #[serde(default)]
    default: Option<String>,
}

fn comment_rule(text: Option<&str>) -> Result<CommentRule> {
    let text = text.unwrap_or("none");
    CommentRule::parse(text)
        .ok_or_else(|| anyhow!("comment must be none, optional or required, not {text:?}"))
}

/// The ask's rows, checked as the Inbox checks them when asked.
fn items(args: Vec<ItemArgs>) -> Result<Vec<DecisionItem>> {
    let mut items = args
        .into_iter()
        .map(|item| {
            let input = item.input.as_deref().unwrap_or("optional");
            Ok(DecisionItem {
                input: CommentRule::parse(input).ok_or_else(|| {
                    anyhow!("item input must be none, optional or required, not {input:?}")
                })?,
                key: item.key,
                label: item.label,
                description: item.description,
                checked: item.checked,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    validate_items(&mut items).map_err(|error| anyhow!("{error}"))?;
    Ok(items)
}

/// `ask.host` and `notify.host`'s checks before their effect, for a dry run: the
/// arguments an ask refuses and the subjects the run may not read.
pub(super) async fn authorize(app: &Application, ctx: &RunContext, call: &Call) -> Result<()> {
    match call.name.as_str() {
        "ask.host" => {
            let args: AskArgs = decode(call)?;
            comment_rule(args.comment.as_deref())?;
            for choice in &args.choices {
                comment_rule(choice.comment.as_deref())?;
            }
            items(args.items)?;
            if args.default.is_some() && args.deadline.is_none() {
                bail!("a default answers at the deadline; set deadline too");
            }
            deadline(ctx, args.deadline.as_deref())?;
            references(app, ctx, &args.about, true).await?;
        }
        "notify.host" => {
            let args: NotifyArgs = decode(call)?;
            references(app, ctx, &args.about, true).await?;
        }
        _ => {}
    }
    Ok(())
}

/// Asks and parks on the decision. A deadline with a default is the Inbox's (the default
/// answers when it passes); a deadline without one is also the wait's, which then times out,
/// and the decision expires unanswered at it.
async fn ask(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: AskArgs = decode(call)?;
    let comment = comment_rule(args.comment.as_deref())?;
    let choices = args
        .choices
        .into_iter()
        .map(|choice| {
            Ok(DecisionChoice {
                comment: comment_rule(choice.comment.as_deref())?,
                key: choice.key,
                label: choice.label,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let items = items(args.items)?;
    if args.default.is_some() && args.deadline.is_none() {
        bail!("a default answers at the deadline; set deadline too");
    }
    let deadline = deadline(ctx, args.deadline.as_deref())?;
    let about = references(app, ctx, &args.about, false).await?;
    let thread = thread(ctx);
    if let Some(open) = open_question(app, ctx, &thread).await? {
        return Ok(parked(&open));
    }
    let request = AskRequest {
        project: ctx.project.clone(),
        asker: ctx.actor.clone(),
        run: Some(ctx.run.clone()),
        idx: Some(i64::from(ctx.index)),
        thread: Some(thread),
        title: args.title.unwrap_or_default(),
        body: args.text,
        about,
        choices,
        comment,
        items,
        // Without a default the decision still carries the deadline: the Inbox expires it
        // then, so an answer and the timeout are one transition on the decision.
        deadline_ms: deadline,
        default_choice: args.default,
    };
    let decision = Inbox::new(app)
        .ask(request, Viewer::Any)
        .await
        .map_err(|error| anyhow!("{error}"))?;
    Ok(parked(&decision))
}

/// The thread of the run's asks at this call site: `run:<run>:<file>:<line>`, the file empty
/// for the flow's own. The journal index would name one ask, never its repeats; it stands in
/// for a call journaled without its place.
fn thread(ctx: &RunContext) -> String {
    match &ctx.place {
        Some(place) => format!("run:{}:{}:{}", ctx.run, place.path, place.line),
        None => format!("run:{}:{}", ctx.run, ctx.index),
    }
}

/// This step's own question, asked before a crash and still open: the call's journal index
/// tells it from another ask of the same call site, the thread from the engine's question
/// about the uncertain call.
async fn open_question(
    app: &Application,
    ctx: &RunContext,
    thread: &str,
) -> Result<Option<Decision>> {
    let open = app
        .services
        .decisions
        .open()
        .await
        .map_err(|error| anyhow!("{error}"))?;
    Ok(open.into_iter().find(|decision| {
        decision.run.as_deref() == Some(ctx.run.as_str())
            && decision.idx == Some(i64::from(ctx.index))
            && decision.thread == thread
    }))
}

/// The wait on a step's question. The decision's deadline is also the wait's unless a default
/// answers at it.
fn parked(decision: &Decision) -> Executed {
    Executed::Wait {
        spec: WaitSpec::Decision {
            decision: decision.id.clone(),
        },
        deadline_ms: decision
            .deadline_ms
            .filter(|_| decision.default_choice.is_none()),
        effect: json!({ "decision": decision.id }),
    }
}

/// The decision's `about`, each subject one the run may read. A dry run's placeholders
/// (`dry`) pass unchecked; a real run has none.
async fn references(
    app: &Application,
    ctx: &RunContext,
    about: &Json,
    dry: bool,
) -> Result<Vec<Reference>> {
    let mut references = Vec::new();
    for subject in Subject::list(about)? {
        if dry && super::dry::is_placeholder(subject.link().1) {
            continue;
        }
        match &subject {
            Subject::Card(card) => {
                let readable = ctx.permissions.board_access >= BoardAccess::Read
                    && ctx.permissions.sees_board(&ctx.project, Some(&ctx.project));
                if !readable {
                    bail!("No card `{card}` in this project.");
                }
            }
            Subject::Task(id) => {
                let task = app.sessions.task_store().task_any_async(id).await?;
                if !task.is_some_and(|task| tasks::readable(ctx, &task)) {
                    bail!("No task `{id}` in this project.");
                }
            }
            Subject::Worktree(_) | Subject::Run(_) => {}
        }
        references.push(reference(subject));
    }
    Ok(references)
}

#[derive(Deserialize)]
struct NotifyArgs {
    text: String,
    #[serde(default)]
    about: Json,
}

/// A notice in the Inbox until the user dismisses it, titled by the run and its first line, and
/// linked to the run and what it is about.
async fn notify(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: NotifyArgs = decode(call)?;
    // Checked like an ask's subjects: their labels say what the run may read.
    let mut about = references(app, ctx, &args.about, false).await?;
    about.truncate(MAX_ABOUT);
    if !about
        .iter()
        .any(|named| named.kind == RefKind::Run && named.id == ctx.run)
    {
        about.insert(0, Reference::new(RefKind::Run, ctx.run.clone()));
    }
    let about = Inbox::new(app).label_notice(&ctx.project, about).await;
    let settings = app
        .config_authority
        .read_config()
        .await
        .daemon
        .notifications
        .clone();
    let (title, body) = headline(&args.text);
    app.services.notifications.raise(
        &settings,
        NotificationDraft {
            kind: NotificationKind::FlowNotice,
            session: String::new(),
            title: format!("{}: {title}", ctx.actor.label()),
            body,
            task_id: String::new(),
            decision: None,
            about,
            project: ctx.project.clone(),
        },
    );
    nothing()
}

/// An alert for a failed run until the user dismisses it: its flow and subject, the error's
/// first line, and links to the run and the subject. The daemon raises it, so the run's own
/// read scope does not apply; the Inbox is the user's.
pub(crate) async fn report_failed_run(app: &Application, failed: FailedRun) {
    let mut about = vec![Reference::new(RefKind::Run, failed.run.clone())];
    // An agent, or anything else without a link, is named in the title only.
    let linked = failed.subject.as_ref().map(Subject::list);
    if let Some(Ok(subjects)) = linked {
        about.extend(subjects.into_iter().map(reference));
    }
    let about = Inbox::new(app).label_notice(&failed.project, about).await;
    let settings = app
        .config_authority
        .read_config()
        .await
        .daemon
        .notifications
        .clone();
    let run = Actor::Run {
        flow: failed.flow,
        run: failed.run,
    };
    let subject = failed
        .subject
        .as_ref()
        .and_then(|subject| subject.get("label"))
        .and_then(Json::as_str)
        .map(|label| format!(" for {}", first_line(label, NOTICE_TITLE_CHARS)))
        .unwrap_or_default();
    let dry = if failed.dry_run { " (dry run)" } else { "" };
    app.services.notifications.raise(
        &settings,
        NotificationDraft {
            kind: NotificationKind::FlowFailed,
            session: String::new(),
            title: format!("{} failed{subject}{dry}", run.label()),
            body: first_line(&failed.error, FAILURE_CHARS),
            task_id: String::new(),
            decision: None,
            about,
            project: failed.project,
        },
    );
}

/// A subject as the Inbox names it, before its label.
fn reference(subject: Subject) -> Reference {
    match subject {
        Subject::Worktree(id) => Reference::new(RefKind::Worktree, id),
        Subject::Card(card) => Reference::new(RefKind::Card, card),
        Subject::Task(id) => Reference::new(RefKind::Task, id),
        Subject::Run(id) => Reference::new(RefKind::Run, id),
    }
}

/// A notice's first line, for the title, and the rest; the whole text again when the title
/// cuts the line short.
fn headline(text: &str) -> (String, String) {
    let text = text.trim();
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let first = first.trim_end();
    if first.chars().count() <= NOTICE_TITLE_CHARS {
        return (first.to_owned(), rest.trim().to_owned());
    }
    let cut = first
        .chars()
        .take(NOTICE_TITLE_CHARS - 1)
        .collect::<String>();
    (format!("{cut}…"), text.to_owned())
}

/// Re-checks a `Decision` wait: the answer once given (by the user, or by the deadline's
/// default), pending while open, an error once withdrawn or gone. A failed read is the
/// caller's to retry.
pub(super) async fn check(app: &Application, decision: &str) -> Result<Checked> {
    if super::dry::is_placeholder(decision) {
        return Ok(Checked::Ready(Outcome::Error(format!(
            "decision {decision} exists only in a dry run"
        ))));
    }
    let found = app
        .services
        .decisions
        .get(decision)
        .await
        .map_err(|error| anyhow!("{error}"))?;
    Ok(match found {
        None => Checked::Ready(Outcome::Error(format!("no decision {decision}"))),
        Some(found) => match answer(&found) {
            Some(answer) => Checked::Ready(Outcome::Value(serde_json::to_value(answer)?)),
            None if found.state == DecisionState::Open => Checked::Pending,
            None => Checked::Ready(Outcome::Error(format!(
                "decision {decision} was {}",
                found.state.as_str()
            ))),
        },
    })
}

/// A closed decision's answer as a flow reads it; None while open or once withdrawn.
fn answer(decision: &Decision) -> Option<values::Answer> {
    let record = decision.answer.as_ref()?;
    Some(values::Answer {
        decision: decision.id.clone(),
        choice: record.choice.clone(),
        comment: record.comment.clone(),
        by: record.by.as_str().to_owned(),
        expired: record.by == AnsweredBy::Deadline,
        items: record
            .items
            .iter()
            .map(|item| values::ItemAnswer {
                key: item.key.clone(),
                checked: item.checked,
                text: item.text.clone(),
            })
            .collect(),
    })
}

/// Withdraws a cancelled run's open decisions.
pub(super) async fn withdraw_for_run(app: &Application, ctx: &RunContext) -> Result<()> {
    Inbox::new(app)
        .withdraw_for_run(&ctx.run, ctx.actor.clone())
        .await
        .map_err(|error| anyhow!("{error}"))?;
    Ok(())
}

#[cfg(test)]
#[path = "inbox_tests.rs"]
mod tests;
