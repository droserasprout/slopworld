//! Per-listener encoded radio and ICY metadata. A response owns its station socket
//! and registration from opening through disconnect, independently of the shared player.
//! A playlist stream serves one entry per response, chosen by the listener; its title is
//! the entry's. One response per file, because browsers differ on chained Ogg.
//! A browser fetches a whole entry long before it finishes playing it, so a response that
//! delivered its whole body leaves its title behind for that listener's title polls; a
//! disconnect, revocation or shutdown does not.

use super::{
    STREAM_IDLE,
    station_http::{StationHttp, StreamBody},
    station_reach::Reach,
};
use axum::body::Bytes;
use futures::{Stream, stream};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::io::{self, Read};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{mpsc, oneshot, watch};
use uuid::Uuid;

const CHUNK: usize = 16 * 1024;
const MAX_LISTENERS: usize = 64;

#[derive(Default)]
pub(crate) struct Listeners {
    active: Mutex<HashMap<Uuid, Arc<Listener>>>,
    /// Titles of finished responses, oldest first, at most `MAX_LISTENERS`.
    finished: Mutex<VecDeque<(Uuid, String)>>,
    shutdown: watch::Sender<bool>,
}

#[derive(Default)]
struct Listener {
    title: Mutex<Option<String>>,
    cancelled: Arc<AtomicBool>,
    /// The station body reached its end and every byte was handed to the response.
    delivered: AtomicBool,
}

#[derive(Debug)]
pub(crate) enum OpenError {
    Duplicate,
    Revoked,
    Unavailable,
    Station(io::Error),
}

impl Listeners {
    /// The listener's current title, or `None` when no response is open for it.
    pub(crate) fn title(&self, id: Uuid) -> Option<Option<String>> {
        let active = self.active.lock().unwrap_or_else(|p| p.into_inner());
        let listener = active.get(&id)?;
        Some(
            listener
                .title
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
        )
    }

    /// `title`, falling back to the title a finished response left for this listener.
    pub(crate) fn last_title(&self, id: Uuid) -> Option<Option<String>> {
        self.title(id).or_else(|| {
            let finished = self.finished.lock().unwrap_or_else(|p| p.into_inner());
            finished
                .iter()
                .rev()
                .find(|(owner, _)| *owner == id)
                .map(|(_, title)| Some(title.clone()))
        })
    }

    fn retire_title(&self, id: Uuid, title: Option<String>) {
        let mut finished = self.finished.lock().unwrap_or_else(|p| p.into_inner());
        finished.retain(|(owner, _)| *owner != id);
        if let Some(title) = title {
            if finished.len() >= MAX_LISTENERS {
                finished.pop_front();
            }
            finished.push_back((id, title));
        }
    }

    pub(crate) fn shutdown(&self) {
        let active = self.active.lock().unwrap_or_else(|p| p.into_inner());
        self.shutdown.send_replace(true);
        for listener in active.values() {
            listener.cancelled.store(true, Ordering::Release);
        }
    }

    fn register(self: &Arc<Self>, id: Uuid) -> Result<Registration, OpenError> {
        let mut active = self.active.lock().unwrap_or_else(|p| p.into_inner());
        // Each live listener can occupy one blocking station read and one HTTP connection.
        let at_capacity = active.len() >= MAX_LISTENERS;
        if *self.shutdown.borrow() {
            return Err(OpenError::Unavailable);
        }
        let std::collections::hash_map::Entry::Vacant(slot) = active.entry(id) else {
            return Err(OpenError::Duplicate);
        };
        if at_capacity {
            return Err(OpenError::Unavailable);
        }
        let listener = slot.insert(Arc::default()).clone();
        drop(active);
        // A reused ID starts without the previous response's title.
        self.retire_title(id, None);
        Ok(Registration {
            owner: self.clone(),
            id,
            listener,
        })
    }

    pub(crate) async fn open(
        self: &Arc<Self>,
        id: Uuid,
        url: String,
        entry: Option<usize>,
        revoked: impl Future<Output = ()> + Send + 'static,
    ) -> Result<
        (
            String,
            impl Stream<Item = io::Result<Bytes>> + Send + 'static,
        ),
        OpenError,
    > {
        let registration = self.register(id)?;
        let listener = registration.listener.clone();
        let opening = async move {
            tokio::task::spawn_blocking(move || {
                // Playlist entries come from the upstream: they keep the catalog URL's reach.
                let reach = Reach::of_station(&url);
                let url = if super::m3u::is_playlist_url(&url) {
                    let entries = super::m3u::fetch(&url, listener.cancelled.clone())
                        .map_err(|error| io::Error::other(format!("{error:#}")))?;
                    // Listeners count up past the end; the playlist loops.
                    let Some(chosen) = entries.get(entry.unwrap_or(0) % entries.len()) else {
                        return Err(io::Error::other("empty playlist"));
                    };
                    *listener.title.lock().unwrap_or_else(|p| p.into_inner()) =
                        Some(chosen.title.clone());
                    chosen.url.clone()
                } else {
                    url
                };
                let http = StationHttp::new(reach, listener.cancelled.clone(), STREAM_IDLE);
                http.open(&url, move |title| {
                    *listener.title.lock().unwrap_or_else(|p| p.into_inner()) = title;
                })
            })
            .await
        };
        let mut revoked = Box::pin(revoked);
        let (content_type, reader) = tokio::select! {
            biased;
            () = &mut revoked => return Err(OpenError::Revoked),
            result = opening => result,
        }
        .map_err(|error| OpenError::Station(io::Error::other(error)))?
        .map_err(OpenError::Station)?;

        Ok((content_type, registration.chunks(reader, revoked)))
    }
}

struct Registration {
    owner: Arc<Listeners>,
    id: Uuid,
    listener: Arc<Listener>,
}

impl Registration {
    fn chunks(
        self,
        reader: StreamBody,
        revoked: impl Future<Output = ()> + Send + 'static,
    ) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
        // The owner can release the socket on rotation even while Hyper is backpressured.
        // Each downstream pull authorizes exactly one read.
        let mut shutdown = self.owner.shutdown.subscribe();
        let (demand, requests) = mpsc::channel(1);
        tokio::spawn(async move {
            tokio::select! {
                biased;
                () = revoked => {},
                _ = shutdown.wait_for(|stopping| *stopping) => {},
                delivered = serve_chunks(reader, requests) => {
                    self.listener.delivered.store(delivered, Ordering::Release);
                },
            }
            drop(self);
        });
        stream::unfold(demand, |demand| async move {
            let (reply, chunk) = oneshot::channel();
            demand.send(reply).await.ok()?;
            Some((chunk.await.ok()?, demand))
        })
    }
}

/// Returns whether the body ended after every chunk was sent.
async fn serve_chunks(
    mut reader: StreamBody,
    mut requests: mpsc::Receiver<oneshot::Sender<io::Result<Bytes>>>,
) -> bool {
    while let Some(mut reply) = requests.recv().await {
        let read = tokio::task::spawn_blocking(move || {
            let mut buffer = vec![0; CHUNK];
            let count = reader.read(&mut buffer)?;
            buffer.truncate(count);
            Ok::<_, io::Error>((Bytes::from(buffer), reader))
        });
        let result = tokio::select! {
            () = reply.closed() => return false,
            result = read => result.map_err(io::Error::other).and_then(|chunk| chunk),
        };
        match result {
            Ok((chunk, next)) => {
                if chunk.is_empty() {
                    return true;
                }
                if reply.send(Ok(chunk)).is_err() {
                    return false;
                }
                reader = next;
            }
            Err(error) => {
                drop(reply.send(Err(error)));
                return false;
            }
        }
    }
    false
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.listener.cancelled.store(true, Ordering::Release);
        let title = self
            .listener
            .delivered
            .load(Ordering::Acquire)
            .then(|| {
                self.listener
                    .title
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone()
            })
            .flatten();
        let mut active = self.owner.active.lock().unwrap_or_else(|p| p.into_inner());
        // Only this registration's slot: a reused ID may already belong to a newer one.
        if active
            .get(&self.id)
            .is_some_and(|current| Arc::ptr_eq(current, &self.listener))
        {
            active.remove(&self.id);
            drop(active);
            self.owner.retire_title(self.id, title);
        }
    }
}

#[cfg(test)]
#[path = "relay_tests.rs"]
mod tests;
