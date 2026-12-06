//! Syntax preview HTTP boundary; files::highlighting owns tool execution and styling.
use super::{ApiResult, App, err};
use crate::api::{
    protobuf::{Proto, domain},
    types::HighlightReq,
};
use crate::{files::highlighting as service, shared::wire};
use axum::{
    extract::{Query, State},
    http::StatusCode,
};

#[derive(Default, serde::Deserialize)]
pub(crate) struct HighlightThemesQuery {
    pub command: Option<String>,
}

pub(crate) async fn highlight_themes(
    State(m): State<App>,
    Query(q): Query<HighlightThemesQuery>,
) -> ApiResult<wire::HighlightThemes> {
    let saved = m
        .config_authority
        .read_config()
        .await
        .settings
        .commands
        .highlighter
        .clone();
    let command = match q.command {
        // A GET is easier to forge than a mutation, so a draft may only name a program
        // looked up on PATH or the one the saved setting already runs.
        Some(draft) => {
            if !service::draft_program_allowed(&draft, &saved) {
                return Err(err(
                    StatusCode::BAD_REQUEST,
                    "Name the highlighter by its program name, such as bat, or save the setting first.",
                ));
            }
            draft
        }
        None => saved,
    };
    let catalog = service::themes(&command)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::HighlightThemes {
        engine: catalog.engine,
        themes: catalog.themes,
    }))
}

pub(crate) async fn highlight(
    State(m): State<App>,
    Proto(q): Proto<wire::HighlightReq>,
) -> ApiResult<wire::TextResult> {
    let q: HighlightReq = domain(q)?;
    let command = q.command.unwrap_or(
        m.config_authority
            .read_config()
            .await
            .clone()
            .settings
            .commands
            .highlighter,
    );
    let text = service::highlight(&command, &q.engine, &q.theme, &q.language, &q.text)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, e))?;
    Ok(Proto(wire::TextResult {
        bytes: text.len() as u64,
        text,
        ..Default::default()
    }))
}
#[cfg(test)]
#[path = "highlighting_tests.rs"]
mod tests;
