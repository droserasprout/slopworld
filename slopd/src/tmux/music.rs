//! Private managed-player markers and applied-volume recovery metadata.
use anyhow::Result;

impl crate::tmux::Tmux {
    pub(crate) async fn mark_ncspot(&self, name: &str) -> Result<()> {
        self.set_option(name, "@slopworld_ncspot", "1").await?;
        Ok(())
    }

    pub(crate) async fn is_ncspot(&self, name: &str) -> bool {
        self.option(name, "@slopworld_ncspot").await.as_deref() == Some("1")
    }

    /// Whether `name` still carries the player marker; `Err` when tmux could not answer.
    /// A missing session fails the query too, so a listing tells it from a probe failure:
    /// only a confirmed absence may end the player.
    pub(crate) async fn ncspot_marked(&self, name: &str) -> Result<bool> {
        match self.query_option(name, "@slopworld_ncspot").await {
            Ok(value) => Ok(value.as_deref() == Some("1")),
            Err(error) if self.list_checked().await?.iter().any(|s| s == name) => Err(error),
            Err(_) => Ok(false),
        }
    }

    pub(crate) async fn ncspot_volume(&self, name: &str) -> Option<f32> {
        self.option(name, "@slopworld_ncspot_volume")
            .await?
            .parse::<f32>()
            .ok()
            .filter(|volume| (0.0..=1.0).contains(volume))
    }

    pub(crate) async fn set_ncspot_volume(&self, name: &str, volume: f32) -> Result<()> {
        self.set_option(name, "@slopworld_ncspot_volume", &volume.to_string())
            .await?;
        Ok(())
    }

    pub(crate) async fn mark_librespot(&self, name: &str) -> Result<()> {
        self.set_option(name, "@slopworld_librespot", "1").await?;
        Ok(())
    }

    pub(crate) async fn is_librespot(&self, name: &str) -> bool {
        self.option(name, "@slopworld_librespot").await.as_deref() == Some("1")
    }
}

#[cfg(test)]
#[path = "music_tests.rs"]
mod tests;
