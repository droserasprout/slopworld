//! `ask.host` and `notify.host`, and the decision half of a cancelled run, behind
//! [`Inbox`]: the Inbox (decisions, notices) is M4's (`application/inbox.rs`), so the
//! executor states what it needs here and tests with a fake. M4 implements it (`ask` with
//! thread `run:<run>:<index>`, `withdraw_for_run`).
use std::future::Future;

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::args::decode;
use super::deadline;
use super::nothing;
use crate::flows::api::call::Call;
use crate::flows::api::values;
use crate::flows::events::Actor;
use crate::flows::exec::{Checked, Executed, RunContext};
use crate::flows::store::{CommentRule, DecisionChoice, Outcome, WaitSpec};

/// A run's question to the user.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Question {
    /// `run:<run>:<index>`: one Inbox item per run and step; a repeated ask shows the
    /// earlier answers of the same thread.
    pub(crate) thread: String,
    pub(crate) run: String,
    /// Project ID.
    pub(crate) project: String,
    pub(crate) asker: Actor,
    pub(crate) title: Option<String>,
    /// Markdown.
    pub(crate) text: String,
    /// What it is about: `$ref` values (worktrees, cards, tasks, runs).
    pub(crate) about: Json,
    /// Empty for an open question, which then takes a comment.
    pub(crate) choices: Vec<DecisionChoice>,
    pub(crate) comment: CommentRule,
    /// With `default`: the default answers when the deadline passes.
    pub(crate) deadline_ms: Option<u64>,
    pub(crate) default: Option<String>,
}

/// A transient notice (not an Inbox item).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Notice {
    pub(crate) run: String,
    pub(crate) project: String,
    pub(crate) sender: Actor,
    pub(crate) text: String,
    pub(crate) about: Json,
}

pub(crate) trait Inbox: Send + Sync {
    /// Asks the user; answers the decision's ID. The question is durable when it returns.
    fn ask(&self, question: Question) -> impl Future<Output = Result<String>> + Send;

    /// The decision's answer once given (by the user, or by the deadline's default), None
    /// while open. A withdrawn or unknown decision is an error.
    fn answer(&self, decision: &str)
    -> impl Future<Output = Result<Option<values::Answer>>> + Send;

    fn notify(&self, notice: Notice) -> impl Future<Output = Result<()>> + Send;

    /// Withdraws the run's open decisions (a cancelled run).
    fn withdraw_for_run(&self, run: &str) -> impl Future<Output = Result<()>> + Send;
}

/// Until the Inbox lands: asks and notices are refused, and a run has nothing to withdraw.
pub(crate) struct Unavailable;

impl Inbox for Unavailable {
    async fn ask(&self, _question: Question) -> Result<String> {
        bail!("the Inbox is not available yet")
    }

    async fn answer(&self, decision: &str) -> Result<Option<values::Answer>> {
        bail!("no decision {decision}")
    }

    async fn notify(&self, _notice: Notice) -> Result<()> {
        bail!("the Inbox is not available yet")
    }

    async fn withdraw_for_run(&self, _run: &str) -> Result<()> {
        Ok(())
    }
}

pub(super) async fn execute<I: Inbox>(
    inbox: &I,
    ctx: &RunContext,
    call: &Call,
) -> Result<Executed> {
    match call.name.as_str() {
        "ask.host" => ask(inbox, ctx, call).await,
        "notify.host" => notify(inbox, ctx, call).await,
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
struct AskArgs {
    text: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    about: Json,
    #[serde(default)]
    choices: Vec<ChoiceArgs>,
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

/// Asks and parks on the decision. A deadline with a default is the Inbox's to apply (the
/// default answers); a deadline without one is the wait's, which then times out.
async fn ask<I: Inbox>(inbox: &I, ctx: &RunContext, call: &Call) -> Result<Executed> {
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
    if choices.is_empty() && comment == CommentRule::None {
        bail!("an open question (no choices) takes a comment: set comment to optional or required");
    }
    if let Some(default) = &args.default
        && !choices.iter().any(|choice| choice.key == *default)
    {
        bail!("the default {default:?} is none of the choices");
    }
    if args.default.is_some() && args.deadline.is_none() {
        bail!("a default answers at the deadline; set deadline too");
    }
    let deadline = deadline(ctx, args.deadline.as_deref())?;
    let question = Question {
        thread: format!("run:{}:{}", ctx.run, ctx.index),
        run: ctx.run.clone(),
        project: ctx.project.clone(),
        asker: ctx.actor.clone(),
        title: args.title,
        text: args.text,
        about: args.about,
        choices,
        comment,
        deadline_ms: deadline,
        default: args.default.clone(),
    };
    let decision = inbox.ask(question).await?;
    Ok(Executed::Wait {
        spec: WaitSpec::Decision {
            decision: decision.clone(),
        },
        deadline_ms: deadline.filter(|_| args.default.is_none()),
        effect: json!({ "decision": decision }),
    })
}

#[derive(Deserialize)]
struct NotifyArgs {
    text: String,
    #[serde(default)]
    about: Json,
}

async fn notify<I: Inbox>(inbox: &I, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: NotifyArgs = decode(call)?;
    inbox
        .notify(Notice {
            run: ctx.run.clone(),
            project: ctx.project.clone(),
            sender: ctx.actor.clone(),
            text: args.text,
            about: args.about,
        })
        .await?;
    nothing()
}

/// Re-checks a `Decision` wait.
pub(super) async fn check<I: Inbox>(inbox: &I, decision: &str) -> Result<Checked> {
    if super::dry::is_placeholder(decision) {
        bail!("decision {decision} exists only in a dry run");
    }
    Ok(match inbox.answer(decision).await {
        Ok(Some(answer)) => Checked::Ready(Outcome::Value(serde_json::to_value(answer)?)),
        Ok(None) => Checked::Pending,
        Err(error) => Checked::Ready(Outcome::Error(format!("{error:#}"))),
    })
}

#[cfg(test)]
#[path = "inbox_tests.rs"]
mod tests;
