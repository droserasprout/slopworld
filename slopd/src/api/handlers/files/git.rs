//! Git status HTTP projection; repository inspection and counts belong to crate::git.
use super::super::{ApiResult, App, err};
use crate::api::protobuf::path_text;
use crate::api::protobuf::{Proto, Readmitted};
use crate::api::types::GitReq;
use crate::shared::wire;
use axum::{
    extract::{Query, State},
    http::StatusCode,
};

/// Return a project's changed files for the Git view.
/// Clients cannot run `git` inside agent mount namespaces.
/// Paths outside repositories return 200 with `repo: false`.
pub(crate) async fn git_status(
    State(_m): State<App>,
    Query(q): Query<GitReq>,
) -> ApiResult<wire::GitResult> {
    let _perf = crate::perf::timer("http-git");
    if q.path.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "A path is required."));
    }
    let dir = std::path::PathBuf::from(crate::config::expand_home(&q.path));

    let out = crate::git::status_with_counts(&dir, q.counts.unwrap_or(true))
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;

    let Some(mut st) = out else {
        return Ok(Proto(wire::GitResult {
            path: path_text(&dir)?,
            ..Default::default()
        }));
    };
    let stamp = st.stamp.take().unwrap_or_default();
    // A counts read must answer with counts, so only a status-only read can be unchanged.
    if q.counts == Some(false) && !stamp.is_empty() && q.stamp.as_deref() == Some(stamp.as_str()) {
        return Ok(Proto(wire::GitResult {
            repo: true,
            stamp,
            unchanged: true,
            ..Default::default()
        }));
    }
    crate::perf::count("http-git-rows", st.changes.len() as u64);
    let parent = st.parent.map(|parent| wire::GitParent {
        name: parent.name,
        merge_base: parent.merge_base,
        ahead: parent.ahead,
        behind: parent.behind,
        files: parent.changes.into_iter().map(wire_file).collect(),
        truncated: parent.truncated,
        counts_complete: parent.counts_complete,
        added: parent.counts_complete.then_some(parent.added.into()),
        deleted: parent.counts_complete.then_some(parent.deleted.into()),
    });

    Ok(Proto(wire::GitResult {
        repo: true,
        root: path_text(&st.root)?,
        branch: st.branch,
        changed: st.changed as u64,
        added: Some(st.added.into()),
        deleted: Some(st.deleted.into()),
        truncated: st.truncated,
        counts_complete: st.counts_complete,
        files: st.changes.into_iter().map(wire_file).collect(),
        parent,
        stamp,
        ..Default::default()
    }))
}

fn wire_file(c: crate::git::Change) -> wire::GitFile {
    wire::GitFile {
        source: c.source,
        path: c.path,
        status: c.status,
        added: c.added.map(u64::from),
        deleted: c.deleted.map(u64::from),
    }
}

/// Apply a Git mutation to the resolved project checkout.
pub(crate) async fn git_mutation(
    State(m): State<App>,
    Readmitted(q): Readmitted<wire::GitMutationReq>,
) -> ApiResult {
    let result = crate::application::file_actions::FileActions::new(&m)
        .git_mutation(q)
        .await;
    super::super::ack_result(result)
}

pub(crate) async fn git_patch(Proto(q): Proto<wire::GitPatchReq>) -> ApiResult<wire::TextResult> {
    let text = crate::git::patch::read(q.root.as_ref(), &q.mode, &q.paths, &q.base)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::TextResult {
        bytes: text.len() as u64,
        text,
        path: q.root,
        truncated: false,
    }))
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;
