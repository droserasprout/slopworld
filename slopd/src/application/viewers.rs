//! Connected root-client count; the usage and music polls idle while it is zero.
//! The WebSocket boundary holds one `RootViewer` per root connection.
use super::Services;

/// Held by a connected root client for its lifetime.
pub(crate) struct RootViewer(tokio::sync::watch::Sender<usize>);

impl Drop for RootViewer {
    fn drop(&mut self) {
        self.0.send_modify(|viewers| *viewers -= 1);
    }
}

impl Services {
    pub(crate) fn root_viewer(&self) -> RootViewer {
        self.root_viewers.send_modify(|viewers| *viewers += 1);
        RootViewer(self.root_viewers.clone())
    }

    #[cfg(test)]
    pub(crate) fn root_viewer_count(&self) -> usize {
        *self.root_viewers.borrow()
    }
}
