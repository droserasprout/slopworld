//! Worker spawn requests and output; `cli` constructs the owned spawn request.

use super::super::format::{age, emit, print_json};
use super::super::http::{Endpoint, request};
use super::task::print_wait_hint;
use crate::shared::protocol::routes;
use serde_json::{Value, json};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SpawnArgs {
    pub(crate) card: Option<String>,
    pub(crate) name: String,
    pub(crate) project: String,
    pub(crate) template: String,
    pub(crate) durable: bool,
    pub(crate) worktree: String,
    pub(crate) body: String,
    pub(crate) result: Vec<super::task::ResultSpec>,
}

pub(crate) fn run_spawn(
    endpoint: &Endpoint,
    session: &str,
    json: bool,
    args: &SpawnArgs,
) -> Result<(), String> {
    let target = super::board_resolve::attachment_target(endpoint, session, args.card.as_deref())?;
    let mut message = json!({
        "name": args.name,
        "project": args.project,
        "template": args.template,
        "body": args.body,
        "durable": args.durable,
        "worktree": args.worktree,
    });
    if let Some(target) = &target
        && let Some(fields) = message.as_object_mut()
    {
        fields.insert("card_text".into(), json!(target.prompt));
    }
    if !args.result.is_empty()
        && let Some(fields) = message.as_object_mut()
    {
        fields.insert("result".into(), super::task::ResultSpec::json(&args.result));
    }
    let v = request(endpoint, session, "POST", routes::WORKERS, Some(message))?;
    emit(&v, json);
    print_wait_hint(&v, json);
    super::board_resolve::attach_created(endpoint, session, target, &v)
}

pub(crate) fn run_queue(endpoint: &Endpoint, session: &str, json: bool) -> Result<(), String> {
    let v = request(endpoint, session, "GET", routes::WORKER_QUEUE, None)?;
    if json {
        print_json(&v);
    } else {
        print_queue(&v);
    }
    Ok(())
}

fn print_queue(v: &Value) {
    let running = v["running"].as_u64().unwrap_or(0);
    match v["max_running"].as_u64().unwrap_or(0) {
        0 => outln!("running  {running}, no limit"),
        max => outln!("running  {running} of {max}"),
    }
    let empty = Vec::new();
    let workers = v["workers"].as_array().unwrap_or(&empty);
    if workers.is_empty() {
        outln!("queue    empty");
    }
    for (ahead, worker) in workers.iter().enumerate() {
        outln!(
            "{}  {}  {} under {}  {}/{}  queued {}{}",
            ahead + 1,
            worker["task"].as_str().unwrap_or("?"),
            worker["session"].as_str().unwrap_or("?"),
            worker["parent"].as_str().unwrap_or("?"),
            worker["project"].as_str().unwrap_or("?"),
            worker["template"].as_str().unwrap_or("?"),
            age(worker["queued_ms"].as_u64().unwrap_or(0)),
            if worker["durable"].as_bool().unwrap_or(false) {
                ""
            } else {
                "  (one-shot)"
            }
        );
    }
}
