//! `agent.*`: reading agents of the run's project and acting on them. A run reaches an
//! agent as an agent caller would (`tasks::reaches`): prompting is a follow-up without a
//! task (the `followup` scope, delivered like `slopctl task followup`), stopping needs
//! `lifecycle`.
use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::Value as Json;

use super::args::decode;
use super::refs::AgentRef;
use super::tasks::{reaches_session, session};
use super::{done, dry, nothing, project};
use crate::application::{Application, Configuration};
use crate::config::SessionCfg;
use crate::flows::api::call::Call;
use crate::flows::api::values;
use crate::flows::events::Actor;
use crate::flows::exec::{Executed, RunContext};

pub(super) async fn execute(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    match call.name.as_str() {
        "agent.get" => get(app, ctx, call).await,
        "agent.attached" => attached(app, ctx, call).await,
        "agent.prompt" => prompt(app, ctx, call).await,
        "agent.stop" => stop(app, ctx, call).await,
        _ => Err(anyhow!("unknown call {}", call.name)),
    }
}

pub(super) fn value(session: &SessionCfg) -> values::Agent {
    values::Agent {
        id: session.state_id.clone(),
        name: session.name.clone(),
        template: None,
    }
}

/// An agent the run may name: one of its project's, or its owner.
async fn visible(app: &Application, ctx: &RunContext, agent: &AgentRef) -> Result<SessionCfg> {
    let session = session(app, agent)
        .await?
        .ok_or_else(|| anyhow!("the host is no agent"))?;
    let project = project(app, ctx).await?;
    let owner = matches!(&ctx.owner, Actor::Agent { id, .. } if *id == session.state_id);
    if session.project != project.name && !owner {
        bail!("no agent {} in this project", session.name);
    }
    Ok(session)
}

#[derive(Deserialize)]
struct GetArgs {
    name: String,
    // Typed inputs arrive with a stable identity. Plain agent.get calls use a name.
    id: Option<String>,
}

async fn get(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: GetArgs = decode(call)?;
    let agent = match args.id {
        Some(id) => AgentRef::Agent {
            id: Some(id),
            name: args.name,
        },
        None => AgentRef::parse(&Json::String(args.name))?,
    };
    done(value(&visible(app, ctx, &agent).await?))
}

#[derive(Deserialize)]
struct AttachedArgs {
    worktree: String,
}

async fn attached(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: AttachedArgs = decode(call)?;
    if dry::is_placeholder(&args.worktree) {
        return done(Vec::<values::Agent>::new());
    }
    let project = project(app, ctx).await?;
    // Configured agents and running ones (one-shot workers are only running).
    let configured: Vec<(String, String, String, String)> = app
        .config_authority
        .read_config()
        .await
        .sessions
        .iter()
        .map(|s| {
            (
                s.state_id.clone(),
                s.name.clone(),
                s.project.clone(),
                s.worktree.clone(),
            )
        })
        .collect();
    let running = app
        .sessions
        .views()
        .await
        .into_iter()
        .filter(|view| !view.host)
        .map(|view| (view.id, view.name, view.project, view.worktree));
    let mut agents: Vec<values::Agent> = Vec::new();
    for (id, name, in_project, worktree) in configured.into_iter().chain(running) {
        if in_project == project.name
            && worktree == args.worktree
            && !agents.iter().any(|agent| agent.id == id)
        {
            agents.push(values::Agent {
                id,
                name,
                template: None,
            });
        }
    }
    done(agents)
}

#[derive(Deserialize)]
struct PromptArgs {
    agent: Json,
    #[serde(default)]
    text: String,
}

/// `agent.prompt` and `agent.stop`'s checks before their effect, for a dry run (an agent
/// a dry run spawned is a placeholder and passes).
pub(super) async fn authorize(app: &Application, ctx: &RunContext, call: &Call) -> Result<()> {
    let permission = match call.name.as_str() {
        "agent.prompt" => "followup",
        "agent.stop" => "lifecycle",
        _ => return Ok(()),
    };
    let agent = call.args.get("agent").cloned().unwrap_or_default();
    let agent = AgentRef::parse(&agent)?;
    if matches!(&agent, AgentRef::Agent { id: Some(id), .. } if super::dry::is_placeholder(id)) {
        return Ok(());
    }
    let session = visible(app, ctx, &agent).await?;
    reaches_session(app, ctx, &session, permission)
        .await
        .map(drop)
}

/// Types `text` into the agent's prompt and submits it, as a follow-up delivers.
async fn prompt(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: PromptArgs = decode(call)?;
    let session = visible(app, ctx, &AgentRef::parse(&args.agent)?).await?;
    reaches_session(app, ctx, &session, "followup").await?;
    prompt_authorized(app, &session, &args.text).await?;
    nothing()
}

/// Delivers to the authorized `session` by its stable identity: prepared under admission
/// only while its name still belongs to that identity, readiness awaited outside it,
/// submitted under the session operation to that run only.
async fn prompt_authorized(app: &Application, session: &SessionCfg, text: &str) -> Result<()> {
    let target = Configuration::new(app)
        .session_request(
            app.sessions
                .prepare_followup_for(&session.name, &session.state_id, text),
        )
        .await?;
    app.sessions.wait_followup(&target).await?;
    let (sessions, text) = (app.sessions.clone(), text.to_owned());
    app.sessions
        .owned_session_operation(async move { sessions.submit_followup(&target, &text).await })
        .await
}

#[derive(Deserialize)]
struct StopArgs {
    agent: Json,
}

async fn stop(app: &Application, ctx: &RunContext, call: &Call) -> Result<Executed> {
    let args: StopArgs = decode(call)?;
    let session = visible(app, ctx, &AgentRef::parse(&args.agent)?).await?;
    reaches_session(app, ctx, &session, "lifecycle").await?;
    // The authorized agent only: a replacement holding its name since stays running.
    app.sessions
        .stop_identity(&session.name, &session.state_id)
        .await?;
    nothing()
}

#[cfg(test)]
#[path = "agents_tests.rs"]
mod tests;
