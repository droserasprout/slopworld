//! Flows, runs and Inbox HTTP routes (SW-690). Wire shapes are the contract in
//! `shared/slopworld.proto`; these handlers own authorization and projection only. Each stub
//! below answers 501 until its milestone replaces it: flows and runs (M2/M3), decisions and the
//! Inbox (M4). Callers resolve their task identity first, so `caller: true` routes keep the same
//! admission once implemented.
use super::tasks::task_principal;
use super::{ApiResult, App, err};
use crate::api::protobuf::Proto;
use crate::credentials::Cap;
use crate::shared::wire;
use axum::{
    Extension,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};

fn pending<T>(what: &str) -> ApiResult<T> {
    Err(err(
        StatusCode::NOT_IMPLEMENTED,
        format!("{what} is not implemented yet"),
    ))
}

// ── Flows ──

pub(crate) async fn list_flows(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
) -> ApiResult<wire::FlowsReply> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Listing flows")
}

pub(crate) async fn save_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(_q): Proto<wire::FlowSave>,
) -> ApiResult<wire::FlowSource> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Saving flows")
}

pub(crate) async fn one_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
) -> ApiResult<wire::FlowSource> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Reading flows")
}

pub(crate) async fn delete_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
) -> ApiResult<wire::Ack> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Deleting flows")
}

pub(crate) async fn set_flow_settings(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
    Proto(_q): Proto<wire::FlowSettings>,
) -> ApiResult<wire::FlowSummary> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Flow settings")
}

pub(crate) async fn check_flow(
    State(_m): State<App>,
    Proto(_q): Proto<wire::FlowCheckRequest>,
) -> ApiResult<wire::FlowCheckReply> {
    pending("Checking flows")
}

pub(crate) async fn test_flow(
    State(_m): State<App>,
    Path((_project, _name)): Path<(String, String)>,
) -> ApiResult<wire::FlowCheckReply> {
    pending("Testing flows")
}

pub(crate) async fn dry_run_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
    Proto(_q): Proto<wire::FlowDryRun>,
) -> ApiResult<wire::FlowDryRunReply> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Dry runs")
}

pub(crate) async fn start_flow(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path((_project, _name)): Path<(String, String)>,
    Proto(_q): Proto<wire::FlowStart>,
) -> ApiResult<wire::RunSummary> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Starting flows")
}

// ── Runs ──

pub(crate) async fn list_runs(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
) -> ApiResult<wire::RunsReply> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Listing runs")
}

pub(crate) async fn one_run(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(_id): Path<String>,
) -> ApiResult<wire::RunDetail> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Reading runs")
}

pub(crate) async fn act_on_run(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(_id): Path<String>,
    Proto(_q): Proto<wire::RunAction>,
) -> ApiResult<wire::RunSummary> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Run actions")
}

// ── Inbox ──

pub(crate) async fn inbox(State(_m): State<App>) -> ApiResult<wire::InboxReply> {
    pending("The Inbox")
}

pub(crate) async fn list_decisions(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
) -> ApiResult<wire::DecisionsReply> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Listing decisions")
}

pub(crate) async fn ask_decision(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Proto(_q): Proto<wire::DecisionAsk>,
) -> ApiResult<wire::Decision> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Asking decisions")
}

pub(crate) async fn one_decision(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(_id): Path<String>,
) -> ApiResult<wire::Decision> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Reading decisions")
}

pub(crate) async fn withdraw_decision(
    State(_m): State<App>,
    Extension(cap): Extension<Cap>,
    headers: HeaderMap,
    Path(_id): Path<String>,
) -> ApiResult<wire::Ack> {
    let _caller = task_principal(&cap, &headers)?;
    pending("Withdrawing decisions")
}

pub(crate) async fn answer_decision(
    State(_m): State<App>,
    Path(_id): Path<String>,
    Proto(_q): Proto<wire::DecisionReply>,
) -> ApiResult<wire::Decision> {
    pending("Answering decisions")
}
