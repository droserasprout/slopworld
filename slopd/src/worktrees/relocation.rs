//! Catalog-backed checkout moves. Callers retain their operation guards through commit or rollback.
//! Pending records retain both paths across daemon termination; recovery never guesses which tree to delete.

use super::{RelocationIntent, Store, Worktree, WorktreePhase, relocate_tree};
use anyhow::{Result, anyhow};
use std::path::Path;

/// Persistence is selected by the manager; Git relocation never chooses a layout.
pub(crate) trait Persistence {
    fn save_worktree_records(
        &self,
        store: &Store,
    ) -> impl std::future::Future<Output = Result<()>> + Send;
}
pub(crate) struct Relocations {
    original: Store,
    candidate: Store,
    moves: Vec<(usize, Worktree)>,
    completed: usize,
    // A failed move could not restore its checkout; only manual repair clears the intent.
    stranded: bool,
    #[cfg(test)]
    after_first_move: Option<Box<dyn FnOnce() + Send + Sync>>,
    #[cfg(test)]
    repair_failure: Option<super::RepairFailure>,
}

impl Relocations {
    pub(crate) fn new(store: Store, moves: Vec<(usize, Worktree)>) -> Result<Self> {
        let mut candidate = store.clone();
        for (index, destination) in &moves {
            let worktree = candidate
                .worktrees
                .get_mut(*index)
                .ok_or_else(|| anyhow!("relocation source disappeared from the catalog"))?;
            *worktree = destination.clone();
        }
        Ok(Self {
            original: store,
            candidate,
            moves,
            completed: 0,
            stranded: false,
            #[cfg(test)]
            after_first_move: None,
            #[cfg(test)]
            repair_failure: None,
        })
    }

    async fn record_intent(&self, owner: &(impl Persistence + Sync + ?Sized)) -> Result<()> {
        if self.moves.is_empty() {
            return Ok(());
        }
        let mut pending = self.original.clone();
        for (index, destination) in &self.moves {
            let source = pending
                .worktrees
                .get_mut(*index)
                .ok_or_else(|| anyhow!("relocation source disappeared from the catalog"))?;
            source.phase = WorktreePhase::Relocating;
            source.relocation = Some(RelocationIntent {
                source: source.path.clone(),
                destination: destination.path.clone(),
            });
            source.error = format!(
                "Interrupted relocation: the checkout is at {} or {}. Restarting slopd settles it when only one exists.",
                source.path, destination.path
            );
        }
        owner.save_worktree_records(&pending).await
    }

    pub(crate) async fn execute_pending(
        &mut self,
        owner: &(impl Persistence + Sync + ?Sized),
    ) -> Result<()> {
        self.record_intent(owner).await?;
        for (index, destination) in &self.moves {
            let source = self
                .original
                .worktrees
                .get(*index)
                .ok_or_else(|| anyhow!("relocation source disappeared from the catalog"))?;
            let moved = super::relocate_tree_inner(
                source,
                Path::new(&destination.path),
                #[cfg(test)]
                self.repair_failure.take(),
            )
            .await;
            if let Err(failure) = moved {
                // The failed move can itself need manual recovery if Git repair and its rollback fail.
                // Restore earlier successful moves but retain intent for the whole batch.
                self.stranded = !failure.restored;
                let error = failure.error;
                return match self.restore_completed().await {
                    Ok(()) => Err(error),
                    Err(rollback) => Err(anyhow!("{error:#}; rollback also failed: {rollback:#}")),
                };
            }
            self.completed += 1;
            #[cfg(test)]
            if let Some(after_move) = self.after_first_move.take() {
                after_move();
            }
        }
        Ok(())
    }

    pub(crate) fn has_moves(&self) -> bool {
        !self.moves.is_empty()
    }

    pub(crate) fn candidate(&self) -> &Store {
        &self.candidate
    }

    /// On failure, roll records back to `Ready` when every checkout can return; intent
    /// remains only when a checkout is stranded.
    pub(crate) async fn execute_or_restore(
        &mut self,
        owner: &(impl Persistence + Sync + ?Sized),
    ) -> Result<()> {
        let Err(error) = self.execute_pending(owner).await else {
            return Ok(());
        };
        if self.stranded {
            return Err(error);
        }
        match self.rollback(owner).await {
            Ok(()) => Err(error),
            Err(rollback) => Err(anyhow!(
                "{error:#}; restoring the worktree records also failed: {rollback:#}"
            )),
        }
    }

    pub(crate) async fn execute(
        &mut self,
        owner: &(impl Persistence + Sync + ?Sized),
    ) -> Result<()> {
        self.execute_or_restore(owner).await?;
        if !self.moves.is_empty()
            && let Err(error) = owner.save_worktree_records(&self.candidate).await
        {
            return match self.rollback(owner).await {
                Ok(()) => Err(error),
                Err(rollback) => Err(anyhow!("{error:#}; rollback also failed: {rollback:#}")),
            };
        }
        Ok(())
    }

    async fn restore_completed(&mut self) -> Result<()> {
        while self.completed > 0 {
            let Some((index, destination)) = self.moves.get(self.completed - 1) else {
                return Err(anyhow!("completed relocation is missing from its plan"));
            };
            let source = self
                .original
                .worktrees
                .get(*index)
                .ok_or_else(|| anyhow!("relocation source disappeared from the catalog"))?;
            relocate_tree(destination, Path::new(&source.path)).await?;
            self.completed -= 1;
        }
        Ok(())
    }

    pub(crate) async fn rollback(
        &mut self,
        owner: &(impl Persistence + Sync + ?Sized),
    ) -> Result<()> {
        if self.moves.is_empty() {
            return Ok(());
        }
        // A committed candidate may already be on disk. Record reverse recovery intent
        // before moving anything back, so a failed rollback never leaves a ready stale path.
        self.record_intent(owner).await?;
        self.restore_completed().await?;
        owner.save_worktree_records(&self.original).await
    }
}

/// Startup recovery for a record left `Relocating`: when exactly one of the two paths
/// holds a directory, that tree is the checkout. Repair Git's pointers for it and settle
/// the record there as `Ready` (a managed checkout takes its directory's name). Returns
/// false, keeping the intent, when both or neither path exists: only the user can tell
/// which tree to keep, and a forced removal forgets the record without deleting either.
pub(crate) async fn recover(w: &mut Worktree) -> Result<bool> {
    let Some(intent) = w.relocation.clone() else {
        return Ok(false);
    };
    let settled = match (directory(&intent.source)?, directory(&intent.destination)?) {
        (true, false) => intent.source,
        (false, true) => intent.destination,
        _ => return Ok(false),
    };
    let checkout = Path::new(&settled);
    let repository = Path::new(&w.repository);
    // A move never rewrites the checkout's gitfile: it must already point into the
    // recorded repository, so repair never follows a foreign gitfile.
    super::validated_metadata_paths(checkout, Some(repository))?;
    super::git_command(
        repository,
        &["worktree", "repair", &settled],
        &[repository, checkout],
    )
    .await?;
    let top = super::git(checkout, &["rev-parse", "--show-toplevel"]).await?;
    if Path::new(&top).canonicalize()? != checkout.canonicalize()? {
        anyhow::bail!("{settled} has no Git metadata of its own");
    }
    super::validated_metadata_paths(checkout, Some(repository))?;
    if w.managed {
        checkout
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| anyhow!("worktree path has no name"))?
            .clone_into(&mut w.name);
    }
    w.path = settled;
    w.phase = WorktreePhase::Ready;
    w.relocation = None;
    w.error.clear();
    Ok(true)
}

/// Whether `path` is a real directory; a symlink or other file is never a checkout.
fn directory(path: &str) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => Ok(metadata.file_type().is_dir()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
#[path = "relocation_tests.rs"]
mod tests;
