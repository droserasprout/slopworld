//! File-name lookup HTTP decoding and wire projection.
use super::super::{ApiResult, App, err};
use crate::api::{
    protobuf::{Proto, path_text},
    types::FindFilesReq,
};
use crate::{files::find as service, shared::wire};
use axum::{
    extract::{Query, State},
    http::StatusCode,
};

pub(crate) async fn find_files(
    State(_m): State<App>,
    Query(q): Query<FindFilesReq>,
) -> ApiResult<wire::FindFilesResult> {
    let _perf = crate::perf::timer("http-find-files");
    if q.path.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "A path is required."));
    }
    let dir = std::path::PathBuf::from(crate::config::expand_home(&q.path));
    let out = service::find(&dir, &q.q, q.hidden, q.limit)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::FindFilesResult {
        path: path_text(&dir)?,
        files: out
            .files
            .into_iter()
            .map(|file| wire::FoundFile {
                path: file.path,
                score: file.score,
            })
            .collect(),
        truncated: out.truncated,
    }))
}

#[cfg(test)]
#[path = "find_tests.rs"]
mod tests;
