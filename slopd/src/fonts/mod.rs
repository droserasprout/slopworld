//! Installed font discovery and immutable browser font delivery.
//! The API router applies daemon authentication and root admission.

mod cache;
mod fontconfig;
mod opentype;
#[cfg(test)]
mod tests;

use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Result;
use axum::{
    Extension, Json,
    extract::{Path as RoutePath, Query},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use cache::Catalog;
use serde::{Deserialize, Serialize};

const DEFAULT_FAMILIES: &[&str] = &[
    "JetBrainsMono Nerd Font Mono",
    "JetBrains Mono",
    "DejaVu Sans Mono",
    "Noto Sans Mono",
];
const PRIVATE_CATALOG: &str = "private, no-store";
const IMMUTABLE: &str = "private, max-age=31536000, immutable";

#[derive(Clone)]
pub(crate) struct Store {
    root: PathBuf,
    state: Arc<Mutex<State>>,
}

#[derive(Default)]
struct State {
    catalog: Catalog,
    checked: Option<Instant>,
}

impl Store {
    pub(crate) fn system() -> Self {
        Self::new(crate::paths::cache_root().join("browser-fonts"))
    }

    fn new(root: PathBuf) -> Self {
        Self {
            root,
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    fn with_catalog<T>(
        &self,
        use_catalog: impl FnOnce(&mut Catalog, &Path) -> Result<T>,
    ) -> Result<T> {
        // The catalog is a cache of the disk: after a panic mid-update, reload it from disk
        // instead of refusing every font request until restart.
        let mut state = self.state.lock().unwrap_or_else(|poisoned| {
            self.state.clear_poison();
            let mut state = poisoned.into_inner();
            *state = State::default();
            state
        });
        let _disk = self.lock_cache()?;
        if state
            .checked
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(2))
        {
            if !state.catalog.fresh(&self.root) {
                let cached = Catalog::load(&self.root);
                state.catalog = cached;
                if !state.catalog.fresh(&self.root) {
                    state.catalog.rebuild(&self.root)?;
                }
            }
            state.checked = Some(Instant::now());
        }
        use_catalog(&mut state.catalog, &self.root)
    }

    fn lock_cache(&self) -> Result<File> {
        fs::create_dir_all(&self.root)?;
        let disk = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.root.join(".lock"))?;
        disk.lock()?;
        Ok(disk)
    }

    fn catalog(&self, requested: &str) -> Result<FontCatalog> {
        self.with_catalog(|catalog, root| {
            let family = if requested.is_empty() {
                DEFAULT_FAMILIES
                    .iter()
                    .copied()
                    .find(|name| {
                        catalog
                            .faces
                            .iter()
                            .any(|font| font.mono && font.family.eq_ignore_ascii_case(name))
                    })
                    .unwrap_or("monospace")
            } else {
                requested
            };
            let mut order = catalog.chain(root, family)?;
            // Fontconfig's compatibility order excludes color faces. Keep an exact
            // selection first and give browser renderers an emoji fallback as well.
            if let Some(exact) = catalog
                .faces
                .iter()
                .find(|font| font.family.eq_ignore_ascii_case(family))
            {
                order.retain(|name| name != &exact.family);
                order.insert(0, exact.family.clone());
            }
            if let Some(emoji) = catalog
                .faces
                .iter()
                .find(|font| font.family == "Noto Color Emoji")
                && !order.contains(&emoji.family)
            {
                order.push(emoji.family.clone());
            }
            let faces = order
                .into_iter()
                .filter_map(|family| {
                    let font = catalog.faces.iter().find(|font| font.family == family)?;
                    Some(FontFace {
                        family,
                        hash: font.hash.clone(),
                        coverage: font.coverage.clone(),
                    })
                })
                .collect();
            Ok(FontCatalog {
                generation: catalog.generation.clone(),
                families: catalog
                    .faces
                    .iter()
                    .map(|font| FontFamily {
                        family: font.family.clone(),
                        monospace: font.mono,
                    })
                    .collect(),
                faces,
            })
        })
    }

    fn bytes(&self, hash: &str) -> Result<Option<Vec<u8>>> {
        let read = || -> Result<Vec<u8>> {
            let data = fs::read(cache::object(&self.root, hash))?;
            anyhow::ensure!(
                crate::digest::sha256_hex(&data) == hash,
                "font object hash mismatch"
            );
            Ok(data)
        };
        if let Ok(bytes) = read() {
            return Ok(Some(bytes));
        }
        // Unknown hashes don't trigger discovery. Legitimate URLs were
        // published after the index and immutable objects were committed.
        let _disk = self.lock_cache()?;
        if let Ok(bytes) = read() {
            return Ok(Some(bytes));
        }
        let catalog = Catalog::load(&self.root);
        if !catalog.faces.iter().any(|face| face.hash == hash) {
            return Ok(None);
        }
        catalog.restore_object(&self.root, hash)?;
        read().map(Some)
    }
}

#[derive(Deserialize)]
pub(crate) struct FontQuery {
    #[serde(default)]
    family: String,
}

#[derive(Serialize)]
struct FontCatalog {
    generation: String,
    families: Vec<FontFamily>,
    faces: Vec<FontFace>,
}

#[derive(Serialize)]
struct FontFamily {
    family: String,
    monospace: bool,
}

#[derive(Serialize)]
struct FontFace {
    family: String,
    hash: String,
    coverage: Vec<[u32; 2]>,
}

pub(crate) async fn font_catalog(
    Extension(store): Extension<Store>,
    Query(query): Query<FontQuery>,
) -> Response {
    let family = query.family.trim().to_owned();
    if family.len() > 256 || family.chars().any(char::is_control) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match tokio::task::spawn_blocking(move || store.catalog(&family)).await {
        Ok(Ok(catalog)) => {
            ([(header::CACHE_CONTROL, PRIVATE_CATALOG)], Json(catalog)).into_response()
        }
        Ok(Err(error)) => unavailable(error),
        Err(error) => unavailable(error),
    }
}

pub(crate) async fn font_object(
    Extension(store): Extension<Store>,
    RoutePath(hash): RoutePath<String>,
    request: HeaderMap,
) -> Response {
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let etag = format!("\"{hash}\"");
    let bytes = match tokio::task::spawn_blocking(move || store.bytes(&hash)).await {
        Ok(Ok(Some(bytes))) => bytes,
        Ok(Ok(None)) => return StatusCode::NOT_FOUND.into_response(),
        Ok(Err(error)) => return unavailable(error),
        Err(error) => return unavailable(error),
    };
    let content_type = if bytes.starts_with(b"OTTO") {
        "font/otf"
    } else {
        "font/ttf"
    };
    let headers = [
        (header::CONTENT_TYPE, content_type.to_owned()),
        (header::CACHE_CONTROL, IMMUTABLE.to_owned()),
        (header::VARY, "Cookie, X-Slop-Token".to_owned()),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        (header::ETAG, etag.clone()),
    ];
    let not_modified = request
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|values| {
            values.split(',').any(|value| {
                let value = value.trim().trim_start_matches("W/");
                value == "*" || value == etag
            })
        });
    if not_modified {
        (StatusCode::NOT_MODIFIED, headers).into_response()
    } else {
        (headers, bytes).into_response()
    }
}

fn unavailable(error: impl std::fmt::Display) -> Response {
    tracing::warn!(%error, "browser font data unavailable");
    StatusCode::SERVICE_UNAVAILABLE.into_response()
}
