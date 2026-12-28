//! File preview HTTP decoding and projection.
use super::super::{ApiResult, App, err};
use crate::api::{
    protobuf::{Proto, Readmitted, path_text},
    types::ReadReq,
};
use crate::files::preview::{self as service, reader_stat};
use crate::shared::wire;
use axum::{
    extract::{Query, State},
    http::StatusCode,
};

pub(crate) async fn file_stat(
    State(_m): State<App>,
    Query(q): Query<ReadReq>,
) -> ApiResult<wire::FileStatResult> {
    let path = &q.path;
    if path.trim().is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "A path is required."));
    }
    let path = std::path::PathBuf::from(crate::config::expand_home(path));
    let stat = reader_stat(&path)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::FileStatResult {
        is_file: stat.is_file,
        stamp: stat.stamp,
    }))
}

pub(crate) async fn read_file(
    State(_m): State<App>,
    Query(q): Query<ReadReq>,
) -> ApiResult<wire::TextResult> {
    let path = &q.path;
    if path.trim().is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "A path is required."));
    }

    let path = std::path::PathBuf::from(crate::config::expand_home(path));
    let root = q.root.as_deref().map(crate::config::expand_home);
    let head = service::read_text(&path, root.as_deref())
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::TextResult {
        path: path_text(&path)?,
        bytes: head.text.len() as u64,
        text: head.text,
        truncated: head.truncated,
    }))
}

pub(crate) async fn read_image(
    State(_m): State<App>,
    Query(q): Query<ReadReq>,
) -> ApiResult<wire::ImageResult> {
    let path = &q.path;
    if path.trim().is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "A path is required."));
    }

    let path = std::path::PathBuf::from(crate::config::expand_home(path));
    let root = q.root.as_deref().map(crate::config::expand_home);
    let bytes = service::read_image(&path, root.as_deref())
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::ImageResult {
        path: path_text(&path)?,
        bytes: bytes.len() as u64,
        data: bytes,
    }))
}

pub(crate) async fn save_text(Readmitted(q): Readmitted<wire::SaveTextReq>) -> ApiResult {
    let result = tokio::task::spawn_blocking(move || {
        crate::files::edit::save(q.root.as_ref(), q.path.as_ref(), &q.original, &q.text)
    })
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    super::super::ack_result(result)
}

#[cfg(test)]
#[path = "preview_read_tests.rs"]
mod read_tests;
