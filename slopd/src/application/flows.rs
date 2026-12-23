//! The flow store (SW-690 M2): where flows live and who may change them. Coordinates the flow
//! files (`flows::library`), their settings in project config (`ProjectCfg.flows`), the access
//! policy (`flows::access`), the check pipeline (`flows::engine`, evaluated in children) with
//! the live workspace checks (`flows::workspace`), and the `flows` push.
//!
//! - Lock order, everywhere: the session boundary first (shared for reads and starts,
//!   exclusive where configuration is written), then the store's write lock. Nothing takes
//!   the session boundary while it holds the write lock: a change that commits configuration
//!   takes the exclusive boundary before the write lock, and the engine's snapshot and commit
//!   hold (`saved`, `hold`) take no boundary under it.
//! - Nothing that may wait on an evaluation child runs under the exclusive boundary. A change
//!   prepares outside every lock (a save learns the new text's loads and checks and tests it,
//!   a settings change and a settlement check the saved flow; results are kept by their
//!   texts), then commits as one owned task ([`Flows::exclusive`]): the exclusive boundary,
//!   then the write lock, held through revalidation (the texts read again without loads,
//!   unchanged since preparation, or it prepares again), commit and publication, whatever
//!   happens to the request that asked for it. Replies are built after both are released,
//!   from what was prepared. A settlement takes them only when something settles. The router
//!   admits save and settings staged (no boundary while they prepare; the commit
//!   rechecks the credential, 401, and the caller, 403, under the boundary) and delete
//!   exclusively. A save commits its files and its settings
//!   in one recovery journal (`Configuration::update_cfg_with_files`), so a crash leaves both
//!   or neither, and nothing fallible runs after the commit.
//! - Check results are kept by the texts checked (the flow, its tests and the project's other
//!   files) and finished against live configuration on every read: a template, agent, column,
//!   prompt or permission that changes shows at once.
//! - The maintenance tick reloads files edited on disk (they count as the user's: approval
//!   stays) and turns off flows whose owner agent is gone.
//! - The engine reads through [`StoreCatalog`] (its `FlowCatalog`): [`Flows::saved`] (one
//!   snapshot of a flow under the write lock: files, settings, approval and grant together),
//!   [`Flows::active`], [`Flows::hold`] (a start's commit against deletes) and
//!   [`Flows::run_grant`] (a run's stored owner within its pinned limits); runs are its own.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use anyhow::Context;

use super::Application;
use crate::config::transactions::ConfigMutation;
use crate::config::{
    Config, FlowOwner, FlowSettingsCfg, LibraryItemKind, ProjectCfg, valid_flow_name,
};
use crate::flows::access::{
    self, AgentCaller, Caller, FlowState, Grant, Refusal, SettingsChange, Settled, approval_state,
};
use crate::flows::api::decl::FlowDecl;
use crate::flows::api::decl::LimitsSpec;
use crate::flows::engine::check::{CheckReport, CheckRequest, NoWorkspaceChecks};
use crate::flows::engine::daemon::FlowCatalog;
use crate::flows::engine::evaluate::{Sources, sha256_hex};
use crate::flows::engine::host::{
    FlowEntry, Gone, Grant as RunGrant, Granted, Held, RunGrant as HostRunGrant, host_commands,
};
use crate::flows::engine::isolate::{CheckParts, EvalUnavailable, check_parts_isolated};
use crate::flows::events::Actor;
use crate::flows::events::ColumnRef;
use crate::flows::library::{
    FlowFiles, LiveCount, MAX_FILE_BYTES, MAX_FILES, ProjectFiles, Revision, SharedDb,
    TooManyFiles, flow_file, test_file,
};
use crate::flows::store::FlowMode;
use crate::flows::workspace::{LiveWorkspace, Owner};
use futures::future::BoxFuture;

#[path = "flows_approval.rs"]
mod approval;

/// Times a change prepares again when files changed between its preparation and its commit.
const PREPARE_ATTEMPTS: usize = 3;

/// What a save prepared outside every lock.
struct SavePrepared {
    /// Project ID.
    project: String,
    /// The project's files as read (its texts are revalidated under the lock).
    files: ProjectFiles,
    /// The same files with the save applied, the new text's loads learned: the reply's.
    saved_files: ProjectFiles,
    live: BTreeMap<String, LiveCount>,
}

/// What a settings change prepared outside every lock.
struct SettingsPrepared {
    /// Project ID.
    project: String,
    files: ProjectFiles,
    /// The saved flow's check, run in children.
    parts: CheckParts,
}

/// Whether the credential a staged change was admitted with still admits it: the router
/// held no session boundary while the change prepared, so its commit asks again under the
/// exclusive boundary (as `still_admits` is rechecked by every staged route).
pub(crate) type StillAdmitted = Arc<dyn Fn() -> bool + Send + Sync>;

/// For tests, which hold no credential to recheck.
#[cfg(test)]
fn admitted() -> StillAdmitted {
    Arc::new(|| true)
}

/// Files kept changing between a change's preparation and its commit.
fn changed_meanwhile(name: &str) -> FlowError {
    Refusal::Conflict(format!(
        "Flow files changed while flow `{name}` was being changed; try again."
    ))
    .into()
}

/// Check results kept at most; past it the cache starts over.
const MAX_KEPT_CHECKS: usize = 512;

/// Why a flow request did not happen.
#[derive(Debug)]
pub(crate) enum FlowError {
    /// 404.
    NotFound(String),
    Refused(Refusal),
    /// 503: no evaluation child was free (a busy host). Nothing is known; try again.
    Unavailable(String),
    /// 401: the credential a staged change was admitted with was revoked or rotated before
    /// its commit ([`StillAdmitted`]).
    Revoked,
    /// 500: a store or commit failure.
    Internal(anyhow::Error),
}

impl From<Refusal> for FlowError {
    fn from(refusal: Refusal) -> Self {
        FlowError::Refused(refusal)
    }
}

impl From<anyhow::Error> for FlowError {
    /// An unavailable evaluation anywhere in the chain is [`FlowError::Unavailable`].
    fn from(error: anyhow::Error) -> Self {
        if error
            .chain()
            .any(|cause| cause.downcast_ref::<EvalUnavailable>().is_some())
        {
            return FlowError::Unavailable(format!("{error:#}"));
        }
        FlowError::Internal(error)
    }
}

impl std::fmt::Display for FlowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FlowError::NotFound(message) | FlowError::Unavailable(message) => f.write_str(message),
            FlowError::Refused(refusal) => f.write_str(refusal.message()),
            FlowError::Revoked => f.write_str("capability revoked"),
            FlowError::Internal(error) => write!(f, "{error:#}"),
        }
    }
}

type Result<T, E = FlowError> = std::result::Result<T, E>;

/// Daemon-lifetime state of the flow store, beside the other services.
pub(crate) struct FlowsRuntime {
    db_path: std::path::PathBuf,
    db: SharedDb,
    /// Held by every change from its reads through its commit, by the engine's snapshot of a
    /// flow it starts, and by a start's commit (`hold`), so a delete never passes it.
    writes: Arc<tokio::sync::Mutex<()>>,
    /// Children's check results by the texts they checked.
    checks: Mutex<HashMap<String, CheckParts>>,
    /// The flow files' stamps when last reloaded; None before the first reload.
    seen: Mutex<Option<Revision>>,
    /// Departures and configuration at the last owner sweep.
    owners_seen: Mutex<Option<(u64, Arc<Config>)>>,
    /// Test hook: the next change ([`Flows::exclusive`]) waits here before the session
    /// boundary (the owner sweep after its read).
    #[cfg(test)]
    pub(crate) change_pause: super::inbox::Pause,
    /// Test hook: the next check waits here as if its children were still running.
    #[cfg(test)]
    pub(crate) check_pause: super::inbox::Pause,
    /// Test hook: checks the cache does not hold find no free child, as on a busy host.
    #[cfg(test)]
    pub(crate) children_unavailable: std::sync::atomic::AtomicBool,
}

impl FlowsRuntime {
    /// Test hook: checks find no free child (and the check cache is emptied), as on a busy
    /// host after a restart.
    #[cfg(test)]
    pub(crate) fn set_children_unavailable(&self, unavailable: bool) {
        self.children_unavailable
            .store(unavailable, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut checks) = self.checks.lock() {
            checks.clear();
        }
    }

    /// Test hook: drops every kept check, as a restart does.
    #[cfg(test)]
    pub(crate) fn forget_checks(&self) {
        self.checks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    pub(crate) fn new(db_path: std::path::PathBuf) -> Self {
        Self {
            db_path,
            db: SharedDb::default(),
            writes: Arc::new(tokio::sync::Mutex::new(())),
            checks: Mutex::new(HashMap::new()),
            seen: Mutex::new(None),
            owners_seen: Mutex::new(None),
            #[cfg(test)]
            change_pause: Mutex::new(None),
            #[cfg(test)]
            check_pause: Mutex::new(None),
            #[cfg(test)]
            children_unavailable: std::sync::atomic::AtomicBool::new(false),
        }
    }
}

/// A flow as read: its files, settings and the finished check.
#[derive(Clone, Debug)]
pub(crate) struct FlowView {
    /// Project ID.
    pub(crate) project: String,
    pub(crate) name: String,
    pub(crate) settings: FlowSettingsCfg,
    /// `host` or the owner agent's current name.
    pub(crate) owner: String,
    /// `not_required`, `pending` or `approved`.
    pub(crate) approval: &'static str,
    pub(crate) live: LiveCount,
    pub(crate) report: CheckReport,
    pub(crate) text: String,
    /// Empty when the flow has no tests (and for a pinned version).
    pub(crate) test_text: String,
    /// False when a check child was unavailable (a busy host): the report then says nothing
    /// about the flow, and the engine must read it again rather than act on it.
    pub(crate) settled: bool,
    /// The `flow(...)` declaration this check read; None for a library or a flow that does
    /// not evaluate.
    pub(crate) declaration: Option<FlowDecl>,
    /// What an approval covers: this text and every file it loads
    /// (`ProjectFiles::review_hash`).
    pub(crate) review_hash: String,
    /// The saved tests' revision ([`tests_hash`]); empty for a pinned version.
    pub(crate) tests_hash: String,
}

/// A save (`POST /api/flows`).
#[derive(Clone, Debug)]
pub(crate) struct SaveRequest {
    /// ID or name.
    pub(crate) project: String,
    pub(crate) name: String,
    pub(crate) text: String,
    /// None keeps the tests; empty deletes them.
    pub(crate) test_text: Option<String>,
    /// None creates; otherwise the hash of the version this replaces.
    pub(crate) base_hash: Option<String>,
    /// With `test_text` and `base_hash`: the [`tests_hash`] the edit started from (empty when
    /// the flow had no tests).
    pub(crate) base_tests_hash: Option<String>,
}

impl SaveRequest {
    /// The file changes this save commits in `project` (an ID) over `files` as read.
    fn changes(
        &self,
        project: &str,
        files: &ProjectFiles,
    ) -> Vec<crate::storage::transaction::Change> {
        let name = self.name.as_str();
        let file = flow_file(name);
        let mut changes = vec![if files.text(name).is_some() {
            FlowFiles::write(project, &file, &self.text)
        } else {
            FlowFiles::create(project, &file, &self.text)
        }];
        match self.test_text.as_deref() {
            None => {}
            Some("") => {
                if files.test_text(name).is_some() {
                    changes.push(FlowFiles::retire(project, &test_file(name)));
                }
            }
            Some(tests) => changes.push(FlowFiles::write(project, &test_file(name), tests)),
        }
        changes
    }

    /// The name and the texts' sizes.
    fn check(&self) -> Result<()> {
        valid_name(&self.name)?;
        for (what, text) in [
            ("flow", Some(&self.text)),
            ("test", self.test_text.as_ref()),
        ] {
            if text.is_some_and(|text| text.len() > MAX_FILE_BYTES) {
                return Err(Refusal::Invalid(format!(
                    "The {what} text is larger than {} KiB.",
                    MAX_FILE_BYTES >> 10
                ))
                .into());
            }
        }
        Ok(())
    }

    /// The directory stays within [`MAX_FILES`] after the save: its new flow file and tests
    /// count. A save that adds no file is never refused for the count.
    fn check_count(&self, files: &ProjectFiles) -> Result<(), Refusal> {
        let name = &self.name;
        let before = files.on_disk();
        let mut after = before;
        if files.text(name).is_none() {
            after += 1;
        }
        match self.test_text.as_deref() {
            None => {}
            Some("") => after -= usize::from(files.test_text(name).is_some()),
            Some(_) => after += usize::from(files.test_text(name).is_none()),
        }
        if after > MAX_FILES && after > before {
            return Err(Refusal::Invalid(format!(
                "The project holds {before} flow and test files; a project holds at most \
                 {MAX_FILES}. Delete flows to make room."
            )));
        }
        Ok(())
    }

    /// A create finds no file; a replace names the version on disk, and when it replaces
    /// the tests too, the tests on disk (`tests`).
    fn check_base(&self, on_disk: Option<&str>, tests: Option<&str>) -> Result<(), Refusal> {
        let name = &self.name;
        if self.test_text.is_some() && self.base_hash.is_some() && on_disk.is_some() {
            match self.base_tests_hash.as_deref() {
                None => {
                    return Err(Refusal::Conflict(format!(
                        "Replacing the tests of flow `{name}` needs base_tests_hash, the tests_hash the edit started from."
                    )));
                }
                Some(base) if base != tests_hash(tests) => {
                    return Err(Refusal::Conflict(format!(
                        "The tests of flow `{name}` changed since that version; read them again and reapply the edit."
                    )));
                }
                Some(_) => {}
            }
        }
        match (&self.base_hash, on_disk) {
            (None, Some(_)) => Err(Refusal::Conflict(format!(
                "Flow `{name}` exists; replace it with base_hash."
            ))),
            (Some(_), None) => Err(Refusal::Conflict(format!(
                "Flow `{name}` no longer exists; save it without base_hash to create it."
            ))),
            (Some(base), Some(text)) if *base != sha256_hex(text) => {
                Err(Refusal::Conflict(format!(
                    "Flow `{name}` changed since that version; read it again and reapply the edit."
                )))
            }
            _ => Ok(()),
        }
    }
}

/// The flow store's operations over the application.
#[derive(Clone)]
pub(crate) struct Flows {
    app: Application,
}

impl Flows {
    pub(crate) fn new(app: &Application) -> Self {
        Self { app: app.clone() }
    }

    fn runtime(&self) -> &FlowsRuntime {
        &self.app.services.flows
    }

    fn files(&self) -> FlowFiles {
        let runtime = self.runtime();
        let files = FlowFiles::new(
            self.app
                .workspace
                .configuration
                .records
                .binding
                .config
                .clone(),
            runtime.db_path.clone(),
            runtime.db.clone(),
        );
        // Test hook: on a busy host, loads not yet known find no free child either.
        #[cfg(test)]
        let files = files.busy(
            runtime
                .children_unavailable
                .load(std::sync::atomic::Ordering::SeqCst),
        );
        files
    }

    async fn config(&self) -> Arc<Config> {
        self.app.config_authority.snapshot().await
    }

    // ── Callers ────────────────────────────────────────────────────────

    /// The caller behind a resolved task principal: the user, or an agent session with its
    /// stable identity, project and flows permission. One session snapshot gives all three.
    pub(crate) async fn caller(&self, principal: &str) -> Result<Caller> {
        if principal == crate::tasks::HOST {
            return Ok(Caller::Host);
        }
        let session = self
            .app
            .sessions
            .session_cfg(principal)
            .await
            .ok_or_else(|| {
                FlowError::Refused(Refusal::Invalid("task session no longer exists".to_owned()))
            })?;
        if session.state_id.is_empty() {
            return Err(FlowError::Refused(Refusal::Invalid(
                "task session has no stable identity".to_owned(),
            )));
        }
        let project = self
            .config()
            .await
            .project(&session.project)
            .map(|project| project.id.clone());
        Ok(Caller::Agent(AgentCaller {
            identity: session.state_id,
            name: principal.to_owned(),
            project,
            access: session.permissions.flows,
        }))
    }

    // ── Reads ──────────────────────────────────────────────────────────

    /// Whether `project` (an ID) has a saved flow `name`.
    pub(crate) fn has_flow(&self, project: &str, name: &str) -> bool {
        valid_flow_name(name)
            && self
                .files()
                .project_dir(project)
                .join(flow_file(name))
                .is_file()
    }

    /// The flows the caller may see, by project then name. `project` (ID or name) narrows
    /// them; an unknown one, or one the caller may not read, lists nothing.
    pub(crate) async fn list(
        &self,
        caller: &Caller,
        project: Option<&str>,
    ) -> Result<Vec<FlowView>> {
        let config = self.config().await;
        let project_filter = project.filter(|p| !p.is_empty());
        let projects: Vec<&ProjectCfg> = match project_filter {
            Some(wanted) => find_project(&config, wanted).into_iter().collect(),
            None => config.projects.iter().collect(),
        };
        let mut views = Vec::new();
        for project in projects {
            if caller.may_read(&project.id).is_err() {
                continue;
            }
            let files = match self.files().read(&project.id).await {
                Ok(files) => files,
                // One overfull directory hides its own flows, not every project's; asked
                // for by name, it answers why.
                Err(error) if project_filter.is_none() && too_many(&error) => {
                    tracing::warn!("listing flows: {error:#}");
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let live = self.files().live_counts(&project.id).await?;
            for name in files.names() {
                views.push(
                    self.view(&config, project, &files, &name, &live, false)
                        .await,
                );
            }
        }
        Ok(views)
    }

    /// One flow; with `hash`, the version a run pinned, read-only (404 when the store no
    /// longer has it). A pinned version is checked against the project's current files, not
    /// the versions the run pinned of what it loads (`runs.loads`, the engine's): when a
    /// loaded file changed since, its diagnostics and `valid` describe it with today's files.
    pub(crate) async fn read(
        &self,
        caller: &Caller,
        project: &str,
        name: &str,
        hash: Option<&str>,
    ) -> Result<FlowView> {
        let config = self.config().await;
        let project = resolve(&config, project)?;
        valid_name(name)?;
        caller.may_read(&project.id)?;
        let files = self.files().read(&project.id).await?;
        let live = self.files().live_counts(&project.id).await?;
        match hash.filter(|hash| !hash.is_empty()) {
            None => {
                if files.text(name).is_none() {
                    return Err(no_flow(name));
                }
                Ok(self
                    .view(&config, project, &files, name, &live, false)
                    .await)
            }
            // The saved version itself, whichever file first kept its text.
            Some(hash)
                if files
                    .text(name)
                    .is_some_and(|text| sha256_hex(text) == hash) =>
            {
                Ok(self
                    .view(&config, project, &files, name, &live, false)
                    .await)
            }
            Some(hash) => {
                let text = self
                    .files()
                    .kept_source(&project.id, &flow_file(name), hash)
                    .await?
                    .ok_or_else(|| {
                        FlowError::NotFound(format!(
                            "The store has no version {hash} of flow `{name}`."
                        ))
                    })?;
                // Its review hash covers what this version loads, read like the saved files'.
                let mut files = files;
                self.files()
                    .learn(&mut files, &flow_file(name), &text)
                    .await?;
                Ok(self
                    .pinned_view(&config, project, &files, name, text, &live)
                    .await)
            }
        }
    }

    /// Runs the saved tests again (not from the kept results) and reads the flow.
    pub(crate) async fn test(
        &self,
        caller: &Caller,
        project: &str,
        name: &str,
    ) -> Result<FlowView> {
        let config = self.config().await;
        let project = resolve(&config, project)?;
        valid_name(name)?;
        caller.may_read(&project.id)?;
        let files = self.files().read(&project.id).await?;
        if files.text(name).is_none() {
            return Err(no_flow(name));
        }
        let live = self.files().live_counts(&project.id).await?;
        let view = self.view(&config, project, &files, name, &live, true).await;
        // No child ran the check or the tests: no verdict to answer, try again.
        if !view.settled {
            return Err(unavailable(name).into());
        }
        Ok(view)
    }

    /// Checks unsaved text. In a project `caller` may read, `load()` resolves among the
    /// project's saved flows and the live checks run for the owner a save by `caller` would
    /// give the flow; otherwise (no caller, an unknown project) the check is pure.
    pub(crate) async fn check_text(
        &self,
        caller: Option<&Caller>,
        project: &str,
        name: &str,
        text: &str,
        test_text: Option<&str>,
        run_tests: bool,
    ) -> Result<CheckReport> {
        let path = flow_file(name);
        let config = self.config().await;
        let project = caller.and_then(|caller| {
            find_project(&config, project).filter(|p| caller.may_read(&p.id).is_ok())
        });
        let (Some(caller), Some(project)) = (caller, project) else {
            let request = CheckRequest {
                path: &path,
                text,
                test_text,
                run_tests,
                others: &Sources::new(),
            };
            return settled(name, self.checked(&request).await)
                .map(|parts| parts.finish(&path, &NoWorkspaceChecks));
        };
        let files = match self.files().read(&project.id).await {
            Ok(files) => files,
            Err(error) => {
                tracing::warn!("reading flow files for a check: {error:#}");
                ProjectFiles::default()
            }
        };
        let current = files.text(name).and(project.flows.get(name));
        let owner_exists = match current.map(|s| &s.owner) {
            Some(FlowOwner::Agent { id, .. }) => self.agent_exists(id).await,
            _ => true,
        };
        let owner = caller.owner_after_save(current.map(|s| &s.owner), owner_exists);
        let workspace = self
            .live_workspace(&config, project, self.owner(&owner).await)
            .await;
        let others = files.others(name);
        let request = CheckRequest {
            path: &path,
            text,
            test_text,
            run_tests,
            others: &others,
        };
        settled(name, self.checked(&request).await).map(|parts| parts.finish(&path, &workspace))
    }

    // ── Changes ────────────────────────────────────────────────────────

    /// [`Self::save_admitted`] with no credential to recheck.
    #[cfg(test)]
    pub(crate) async fn save(&self, caller: &Caller, request: SaveRequest) -> Result<FlowView> {
        self.save_admitted(caller, request, admitted()).await
    }

    /// Creates or replaces a flow's text and tests. Diagnostics never refuse a save; they
    /// refuse turning the flow on.
    ///
    /// Stages: prepare outside every lock (the files and the new text's loads, its check and
    /// tests, run in children and kept), then commit under the exclusive boundary and the write
    /// lock (revalidate that no file changed since, decide the settings, commit, publish), then
    /// answer from the prepared files once both are released. Files changed between the
    /// stages prepare again.
    ///
    /// `still` is the credential the request was admitted with, asked again under the
    /// exclusive boundary before the commit: a revoked one refuses it ([`FlowError::Revoked`]).
    pub(crate) async fn save_admitted(
        &self,
        caller: &Caller,
        request: SaveRequest,
        still: StillAdmitted,
    ) -> Result<FlowView> {
        request.check()?;
        for _ in 0..PREPARE_ATTEMPTS {
            let prepared = Arc::new(self.prepare_save(caller, &request).await?);
            let (held_caller, held_request, held, held_still) = (
                caller.clone(),
                request.clone(),
                Arc::clone(&prepared),
                Arc::clone(&still),
            );
            let committed = self
                .exclusive(move |this| async move {
                    this.commit_save(&held_still, &held_caller, &held_request, &held)
                        .await
                })
                .await?;
            let Some(settled) = committed else {
                continue;
            };
            for decision in &settled {
                self.withdraw(decision, caller.actor()).await;
            }
            // The committed settings with the prepared files: the check is the one prepared
            // (kept by its texts), and no read can fail.
            let config = self.config().await;
            let Some(project) = find_project(&config, &prepared.project) else {
                return Err(FlowError::NotFound(format!(
                    "The project of flow `{}` was removed.",
                    request.name
                )));
            };
            return Ok(self
                .view(
                    &config,
                    project,
                    &prepared.saved_files,
                    &request.name,
                    &prepared.live,
                    false,
                )
                .await);
        }
        Err(changed_meanwhile(&request.name))
    }

    /// [`Self::save_admitted`]'s first stage, outside every lock: everything that may wait on an
    /// evaluation child. A refusal here is early; the commit decides again on what it reads.
    async fn prepare_save(&self, caller: &Caller, request: &SaveRequest) -> Result<SavePrepared> {
        let config = self.config().await;
        let project = resolve(&config, &request.project)?;
        let name = request.name.as_str();
        let files = self.files().read(&project.id).await?;
        let on_disk = files.text(name);
        let current = on_disk.and(project.flows.get(name));
        caller.may_change(
            &project.id,
            on_disk.map(|_| current.map_or(&FlowOwner::Host, |s| &s.owner)),
        )?;
        request.check_base(on_disk, files.test_text(name))?;
        request.check_count(&files)?;
        // The new text's loads (a busy host answers 503 before anything is written), then its
        // check and tests, kept by their texts for the reply.
        let file = flow_file(name);
        let mut saved_files = files.clone();
        self.files()
            .learn(&mut saved_files, &file, &request.text)
            .await?;
        let saved_files = saved_files.saved(name, &request.text, request.test_text.as_deref());
        self.parts(
            &project.id,
            &saved_files,
            name,
            &request.text,
            saved_files.test_text(name),
            false,
        )
        .await;
        let live = self.files().live_counts(&project.id).await?;
        // Kept before the commit, so a run can pin the version as soon as it is visible.
        self.files()
            .keep_source(&project.id, &file, &request.text)
            .await?;
        Ok(SavePrepared {
            project: project.id.clone(),
            files,
            saved_files,
            live,
        })
    }

    /// [`Self::save_admitted`]'s commit, under the exclusive boundary and the write lock: no child
    /// runs here. None when a file changed since `prepared` was read (prepare again); else
    /// the decisions of the requests to approve the save settled, to withdraw.
    async fn commit_save(
        &self,
        still: &StillAdmitted,
        caller: &Caller,
        request: &SaveRequest,
        prepared: &SavePrepared,
    ) -> Result<Option<Vec<String>>> {
        self.still_caller(still, caller).await?;
        let config = self.config().await;
        let project = resolve(&config, &request.project)?.clone();
        if project.id != prepared.project || !self.unchanged(&project.id, &prepared.files).await? {
            return Ok(None);
        }
        let files = &prepared.files;
        let name = request.name.as_str();
        let kept_name = request.name.clone();
        let on_disk = files.text(name);
        // Settings of a file that is gone describe nothing.
        let current = on_disk.and(project.flows.get(name)).cloned();
        caller.may_change(
            &project.id,
            on_disk.map(|_| current.as_ref().map_or(&FlowOwner::Host, |s| &s.owner)),
        )?;
        request.check_base(on_disk, files.test_text(name))?;
        request.check_count(files)?;
        let owner_exists = match current.as_ref().map(|s| &s.owner) {
            Some(FlowOwner::Agent { id, .. }) => self.agent_exists(id).await,
            _ => true,
        };
        let loaders = files.loaders_of(name);
        let loads = prepared.saved_files.loads_any(name);
        // Plan: the files, and every settings entry the save changes.
        let changes = request.changes(&project.id, files);

        // Requests to approve that the save settles: the flow's own, its loaders' when an
        // agent changed the code under them, and those of settings the commit drops below
        // (their files are gone).
        let present = files.names();
        let mut settled_flows = vec![name.to_owned()];
        if matches!(caller, Caller::Agent(_)) {
            settled_flows.extend(loaders.iter().cloned());
        }
        settled_flows.extend(
            project
                .flows
                .keys()
                .filter(|flow| !present.contains(flow) && flow.as_str() != name)
                .cloned(),
        );
        let settled: Vec<String> = settled_flows
            .iter()
            .filter_map(|flow| project.flows.get(flow)?.approval_request.as_ref())
            .map(|request| request.decision.clone())
            .collect();
        let caller_owned = caller.clone();
        let project_id = project.id.clone();
        let saved = name.to_owned();
        self.configuration()
            .update_cfg_with_files(
                ConfigMutation::Projects,
                move |cfg| {
                    let project = project_mut(cfg, &project_id)?;
                    let requires = project.flow_approval;
                    let next = access::after_save(
                        &caller_owned,
                        requires,
                        current.as_ref(),
                        owner_exists,
                        loads,
                    );
                    project.flows.insert(saved, next);
                    for loader in &loaders {
                        let settings = match project.flows.get(loader) {
                            Some(settings) => settings.clone(),
                            // A loader written on disk has no entry: it is the user's, Off,
                            // and an agent's change under it needs the user's review too.
                            None if matches!(caller_owned, Caller::Agent(_)) => {
                                FlowSettingsCfg::default()
                            }
                            None => continue,
                        };
                        let next = access::after_loaded_save(&caller_owned, requires, &settings);
                        project.flows.insert(loader.clone(), next);
                    }
                    // Settings of files that no longer exist go with this commit.
                    project
                        .flows
                        .retain(|flow, _| present.contains(flow) || *flow == kept_name);
                    Ok(())
                },
                changes,
            )
            .await?;
        self.changed(&project.id).await;
        Ok(Some(settled))
    }

    /// Under the exclusive boundary, before a staged change commits: the credential it was
    /// admitted with still admits it (else 401), and the agent it was admitted as is still
    /// that agent, with the same project and `flows` permission (else 403). Its request held
    /// no boundary while it prepared, so a rotation, a revocation, or a session renamed,
    /// removed or narrowed meanwhile refuses it.
    async fn still_caller(&self, still: &StillAdmitted, caller: &Caller) -> Result<()> {
        if !still() {
            return Err(FlowError::Revoked);
        }
        let Caller::Agent(agent) = caller else {
            return Ok(());
        };
        match self.caller(&agent.name).await {
            Ok(now) if now == *caller => Ok(()),
            _ => Err(Refusal::Forbidden(format!(
                "Session `{}` or its flows permission changed while the change was prepared; \
                 try again.",
                agent.name
            ))
            .into()),
        }
    }

    /// Under the write lock: whether the project's flow and test texts are still `prepared`'s
    /// (read without loads, so no child runs).
    async fn unchanged(&self, project: &str, prepared: &ProjectFiles) -> anyhow::Result<bool> {
        Ok(self.files().read_texts(project).await?.same_texts(prepared))
    }

    /// Deletes a flow and its tests. Refused while it has live runs.
    pub(crate) async fn delete(&self, caller: &Caller, project: &str, name: &str) -> Result<()> {
        valid_name(name)?;
        let (caller, project, name) = (caller.clone(), project.to_owned(), name.to_owned());
        self.exclusive(move |this| async move { this.delete_held(&caller, &project, &name).await })
            .await
    }

    /// [`Self::delete`] under its write lock.
    async fn delete_held(&self, caller: &Caller, project: &str, name: &str) -> Result<()> {
        let config = self.config().await;
        let project = resolve(&config, project)?.clone();
        // The two files alone, not the directory: a directory grown past `MAX_FILES` on disk
        // reads as nothing else, and deleting is how it recovers.
        if !self.files().has_file(&project.id, &flow_file(name)).await? {
            return Err(no_flow(name));
        }
        let has_tests = self.files().has_file(&project.id, &test_file(name)).await?;
        let owner = project
            .flows
            .get(name)
            .map_or(FlowOwner::Host, |settings| settings.owner.clone());
        caller.may_change(&project.id, Some(&owner))?;
        if let Some(run) = self.files().a_live_run(&project.id, name).await? {
            return Err(Refusal::Conflict(format!(
                "Flow `{name}` has live run {run}; cancel its live runs before deleting it."
            ))
            .into());
        }
        let mut changes = vec![FlowFiles::retire(&project.id, &flow_file(name))];
        if has_tests {
            changes.push(FlowFiles::retire(&project.id, &test_file(name)));
        }
        let request = project
            .flows
            .get(name)
            .and_then(|settings| settings.approval_request.clone());
        let project_id = project.id.clone();
        let removed = name.to_owned();
        self.configuration()
            .update_cfg_with_files(
                ConfigMutation::Projects,
                move |cfg| {
                    project_mut(cfg, &project_id)?.flows.remove(&removed);
                    Ok(())
                },
                changes,
            )
            .await?;
        self.changed(&project.id).await;
        if let Some(request) = request {
            self.withdraw(&request.decision, caller.actor()).await;
        }
        Ok(())
    }

    /// [`Self::set_settings_admitted`] with no credential to recheck.
    #[cfg(test)]
    pub(crate) async fn set_settings(
        &self,
        caller: &Caller,
        project: &str,
        name: &str,
        change: SettingsChange,
    ) -> Result<FlowView> {
        self.set_settings_admitted(caller, project, name, change, admitted())
            .await
    }

    /// Changes a flow's mode or approval. An agent's request to turn on a flow that needs
    /// approval asks the user instead (`approval`); the settings stay until the answer.
    ///
    /// Stages as [`Self::save_admitted`]'s: the saved flow's check outside every lock, the decision
    /// and commit under the exclusive boundary and the write lock on files revalidated as
    /// unchanged, the reply after.
    ///
    /// `still` is rechecked at the commit as [`Self::save_admitted`]'s.
    pub(crate) async fn set_settings_admitted(
        &self,
        caller: &Caller,
        project: &str,
        name: &str,
        change: SettingsChange,
        still: StillAdmitted,
    ) -> Result<FlowView> {
        valid_name(name)?;
        for _ in 0..PREPARE_ATTEMPTS {
            // Prepare: the saved flow's files and check (children, kept by their texts).
            let config = self.config().await;
            let project_cfg = resolve(&config, project)?;
            let files = self.files().read(&project_cfg.id).await?;
            let Some(text) = files.text(name) else {
                return Err(no_flow(name));
            };
            let parts = self
                .parts(
                    &project_cfg.id,
                    &files,
                    name,
                    text,
                    files.test_text(name),
                    false,
                )
                .await;
            let prepared = SettingsPrepared {
                project: project_cfg.id.clone(),
                files,
                parts,
            };
            let (held_caller, held_name, held_change, held_still) = (
                caller.clone(),
                name.to_owned(),
                change.clone(),
                Arc::clone(&still),
            );
            let committed = self
                .exclusive(move |this| async move {
                    this.commit_settings(
                        &held_still,
                        &held_caller,
                        &held_name,
                        &held_change,
                        prepared,
                    )
                    .await
                })
                .await?;
            let Some(withdraw) = committed else {
                continue;
            };
            if let Some(decision) = withdraw {
                self.withdraw(&decision, caller.actor()).await;
            }
            return self.read(caller, project, name, None).await;
        }
        Err(changed_meanwhile(name))
    }

    /// [`Self::set_settings_admitted`]'s decision and commit, under the exclusive boundary and the
    /// write lock: the policy reads the prepared check against configuration now, and no child
    /// runs. None when a file changed since it was prepared; else the decision of a request
    /// to approve the change settled, to withdraw.
    async fn commit_settings(
        &self,
        still: &StillAdmitted,
        caller: &Caller,
        name: &str,
        change: &SettingsChange,
        prepared: SettingsPrepared,
    ) -> Result<Option<Option<String>>> {
        self.still_caller(still, caller).await?;
        let config = self.config().await;
        let Some(project) = find_project(&config, &prepared.project).cloned() else {
            return Ok(None);
        };
        if !self.unchanged(&project.id, &prepared.files).await? {
            return Ok(None);
        }
        let files = &prepared.files;
        if files.text(name).is_none() {
            return Err(no_flow(name));
        }
        let current = project.flows.get(name).cloned().unwrap_or_default();
        caller.may_change(&project.id, Some(&current.owner))?;
        let saved = self
            .saved_state_with(&config, &project, files, name, prepared.parts)
            .await;
        let settled = match access::change_settings(caller, &current, saved.state(&project), change)
        {
            // An unchecked flow is no invalid one: the caller tries again, nothing is refused.
            Err(_) if !saved.settled => return Err(unavailable(name).into()),
            settled => settled?,
        };
        match settled {
            Settled::Apply(next) => {
                if next != current || !project.flows.contains_key(name) {
                    let project_id = project.id.clone();
                    let flow = name.to_owned();
                    self.configuration()
                        .update_cfg(ConfigMutation::Projects, move |cfg| {
                            project_mut(cfg, &project_id)?.flows.insert(flow, next);
                            Ok(())
                        })
                        .await?;
                    self.changed(&project.id).await;
                }
                // The change settled any open request to approve.
                Ok(Some(
                    current.approval_request.map(|request| request.decision),
                ))
            }
            Settled::Ask(mode) => {
                let Caller::Agent(agent) = caller else {
                    return Err(FlowError::Internal(anyhow::anyhow!(
                        "only an agent's request asks the user"
                    )));
                };
                self.ask_approval(agent, &project, name, &current, &saved.review_hash, mode)
                    .await?;
                Ok(Some(None))
            }
        }
    }

    // ── Maintenance ────────────────────────────────────────────────────

    /// The tick: reload files edited on disk, settle requests to approve, then turn off flows
    /// whose owner is gone.
    pub(crate) async fn maintain(&self) {
        if let Err(error) = self.reload().await {
            tracing::warn!("reloading flow files failed: {error:#}");
        }
        if let Err(error) = self.settle_requests().await {
            tracing::warn!("settling flow approval requests failed: {error:#}");
        }
        if let Err(error) = self.sweep_owners().await {
            tracing::warn!("turning off flows of departed owners failed: {error:#}");
        }
    }

    /// Files edited outside the daemon: keep each new text by hash and push `flows` for the
    /// projects that changed. They count as the user's edits, so settings stay as they are.
    async fn reload(&self) -> anyhow::Result<()> {
        // A pending recovery journal means files may be mid-commit; the configuration's
        // reload recovers it first.
        let pending = self
            .app
            .workspace
            .configuration
            .records
            .binding
            .journal()
            .map(|journal| journal.try_exists().unwrap_or(true))
            .unwrap_or(true);
        if pending {
            return Ok(());
        }
        let Ok(_writes) = self.runtime().writes.try_lock() else {
            return Ok(());
        };
        let revision = self.files().revision().await?;
        let changed: Vec<String> = {
            let seen = self
                .runtime()
                .seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match seen.as_ref() {
                Some(seen) if *seen == revision => return Ok(()),
                Some(seen) => revision
                    .iter()
                    .filter(|(project, stamps)| seen.get(*project) != Some(stamps))
                    .map(|(project, _)| project.clone())
                    .chain(seen.keys().filter(|p| !revision.contains_key(*p)).cloned())
                    .collect(),
                None => revision.keys().cloned().collect(),
            }
        };
        for project in &changed {
            let files = match self.files().read(project).await {
                Ok(files) => files,
                // Nothing of it runs or lists until files go, which changes its revision; the
                // other projects' edits are still announced.
                Err(error) if too_many(&error) => {
                    tracing::warn!("reloading flow files: {error:#}");
                    continue;
                }
                Err(error) => return Err(error),
            };
            for (path, text) in files.sources() {
                self.files().keep_source(project, path, text).await?;
            }
        }
        *self
            .runtime()
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(revision);
        if !changed.is_empty() {
            self.app
                .services
                .emit(super::Event::FlowsChanged { projects: changed });
        }
        Ok(())
    }

    /// Turns Off every flow whose owner agent no longer exists. Runs when a session was
    /// forgotten or the configuration changed since the last sweep.
    async fn sweep_owners(&self) -> anyhow::Result<()> {
        let departures = self.app.services.inbox.departures.count();
        let config = self.config().await;
        {
            let seen = self
                .runtime()
                .owners_seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if seen
                .as_ref()
                .is_some_and(|(count, cfg)| *count == departures && Arc::ptr_eq(cfg, &config))
            {
                return Ok(());
            }
        }
        // (project, flow, the departed owner's identity)
        let mut gone: Vec<(String, String, String)> = Vec::new();
        for project in &config.projects {
            for (name, settings) in &project.flows {
                if settings.mode != FlowMode::Off
                    && let FlowOwner::Agent { id, .. } = &settings.owner
                    && !self.agent_exists(id).await
                {
                    gone.push((project.id.clone(), name.clone(), id.clone()));
                }
            }
        }
        if !gone.is_empty() {
            let turned_off = gone.clone();
            self.exclusive(move |this| async move {
                this.configuration()
                    .update_cfg(ConfigMutation::Projects, move |cfg| {
                        turn_off(cfg, &turned_off);
                        Ok(())
                    })
                    .await
            })
            .await?;
            for (project, flow, _) in &gone {
                tracing::info!(project = %project, flow = %flow, "turned off a flow whose owner is gone");
            }
            let mut projects: Vec<String> = gone.into_iter().map(|(project, ..)| project).collect();
            projects.dedup();
            self.app
                .services
                .emit(super::Event::FlowsChanged { projects });
        }
        *self
            .runtime()
            .owners_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((departures, self.config().await));
        Ok(())
    }

    // ── Helpers ────────────────────────────────────────────────────────

    fn configuration(&self) -> super::Configuration {
        super::Configuration::new(&self.app)
    }

    /// Runs a change of the store as an owned task: the exclusive session boundary, then the
    /// write lock, both held until `change` ends. Cancelling the caller's future leaves the
    /// task running, so neither is released before the change's commit and publication end.
    /// Inside a shared boundary this panics (`owned_session_operation`): the router admits
    /// changes staged (no boundary) or exclusively, never shared.
    async fn exclusive<T, F, Fut>(&self, change: F) -> T
    where
        F: FnOnce(Flows) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        #[cfg(test)]
        super::inbox::pause_at(&self.runtime().change_pause).await;
        let this = self.clone();
        self.app
            .sessions
            .owned_session_operation(Box::pin(async move {
                let writes = Arc::clone(&this.runtime().writes).lock_owned().await;
                let changed = Box::pin(change(this)).await;
                drop(writes);
                changed
            }))
            .await
    }

    async fn agent_exists(&self, identity: &str) -> bool {
        self.app
            .sessions
            .session_cfg_by_identity(identity)
            .await
            .is_some()
    }

    /// After a commit: the files' new stamps are this store's own, and `flows` is pushed.
    async fn changed(&self, project: &str) {
        if let Ok(revision) = self.files().revision().await {
            let mut seen = self
                .runtime()
                .seen
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(seen) = seen.as_mut() {
                match revision.get(project) {
                    Some(stamps) => {
                        seen.insert(project.to_owned(), stamps.clone());
                    }
                    None => {
                        seen.remove(project);
                    }
                }
            }
        }
        self.app.services.emit(super::Event::FlowsChanged {
            projects: vec![project.to_owned()],
        });
    }

    async fn owner(&self, owner: &FlowOwner) -> Owner {
        match owner {
            FlowOwner::Host => Owner::Present {
                label: crate::tasks::HOST.to_owned(),
                grant: Grant::host(),
            },
            FlowOwner::Agent { id, name } => {
                match self.app.sessions.session_cfg_by_identity(id).await {
                    Some(session) => Owner::Present {
                        label: session.name,
                        grant: Grant::agent(session.permissions, session.workers),
                    },
                    None => Owner::Gone { name: name.clone() },
                }
            }
        }
    }

    /// What the live checks compare a flow of `project` owned by `owner` against.
    async fn live_workspace(
        &self,
        config: &Config,
        project: &ProjectCfg,
        owner: Owner,
    ) -> LiveWorkspace {
        let templates = self
            .app
            .services
            .templates
            .list()
            .await
            .into_iter()
            .map(|template| template.name)
            .collect();
        LiveWorkspace {
            project: project.id.clone(),
            templates,
            agents: config.sessions.iter().map(|s| s.name.clone()).collect(),
            columns: self.columns(config, &project.id).await,
            prompts: config
                .library
                .iter()
                .filter(|item| item.kind == LibraryItemKind::Prompt)
                .map(|item| item.name.clone())
                .collect(),
            owner,
        }
    }

    /// The project board's columns; None when it has none or it cannot be read now.
    async fn columns(&self, config: &Config, project: &str) -> Option<Vec<ColumnRef>> {
        let catalog = self
            .app
            .services
            .boards
            .read(
                super::boards::identities(config),
                super::boards::Read {
                    // A reference that names no card reads the columns alone.
                    cards: vec![String::from("\u{0}")],
                    summary: true,
                    visible: Some(vec![project.to_owned()]),
                    ..super::boards::Read::default()
                },
            )
            .await
            .ok()?;
        catalog
            .boards
            .iter()
            .find(|board| board.id == project && !board.archived)
            .map(|board| {
                board
                    .columns
                    .iter()
                    .map(|column| ColumnRef {
                        id: column.id.clone(),
                        name: column.name.clone(),
                        role: (!column.role.is_empty()).then(|| column.role.clone()),
                    })
                    .collect()
            })
    }

    /// The check's children's part for these texts: kept, or run now (and kept when it
    /// settled anything). `fresh` runs it again whatever is kept.
    async fn parts(
        &self,
        project: &str,
        files: &ProjectFiles,
        name: &str,
        text: &str,
        test_text: Option<&str>,
        fresh: bool,
    ) -> CheckParts {
        let key = check_key(project, files, name, Some(text), test_text);
        if !fresh
            && let Some(parts) = self
                .runtime()
                .checks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&key)
        {
            return parts.clone();
        }
        let path = flow_file(name);
        let others = files.others(name);
        let request = CheckRequest {
            path: &path,
            text,
            test_text,
            run_tests: true,
            others: &others,
        };
        let parts = self.checked(&request).await;
        if parts.settled {
            let mut checks = self
                .runtime()
                .checks
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if checks.len() >= MAX_KEPT_CHECKS {
                checks.clear();
            }
            checks.insert(key, parts.clone());
        }
        parts
    }

    /// The children's part of a check, run now.
    async fn checked(&self, request: &CheckRequest<'_>) -> CheckParts {
        #[cfg(test)]
        super::inbox::pause_at(&self.runtime().check_pause).await;
        #[cfg(test)]
        if self
            .runtime()
            .children_unavailable
            .load(std::sync::atomic::Ordering::SeqCst)
        {
            return crate::flows::engine::isolate::unavailable_parts(request);
        }
        check_parts_isolated(request).await
    }

    async fn view(
        &self,
        config: &Config,
        project: &ProjectCfg,
        files: &ProjectFiles,
        name: &str,
        live: &BTreeMap<String, LiveCount>,
        fresh: bool,
    ) -> FlowView {
        let text = files.text(name).unwrap_or_default().to_owned();
        let test_text = files.test_text(name).map(str::to_owned);
        let parts = self
            .parts(&project.id, files, name, &text, test_text.as_deref(), fresh)
            .await;
        let review_hash = files.review_hash(name, &text);
        FlowView {
            review_hash,
            tests_hash: tests_hash(test_text.as_deref()),
            ..self
                .finish_view(
                    config,
                    project,
                    name,
                    parts,
                    text,
                    test_text.unwrap_or_default(),
                    live,
                )
                .await
        }
    }

    /// The pinned text, with the project's current other files (see [`Self::read`]).
    async fn pinned_view(
        &self,
        config: &Config,
        project: &ProjectCfg,
        files: &ProjectFiles,
        name: &str,
        text: String,
        live: &BTreeMap<String, LiveCount>,
    ) -> FlowView {
        let parts = self
            .parts(&project.id, files, name, &text, None, false)
            .await;
        let review_hash = files.review_hash(name, &text);
        FlowView {
            review_hash,
            ..self
                .finish_view(config, project, name, parts, text, String::new(), live)
                .await
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one view's parts, assembled once"
    )]
    async fn finish_view(
        &self,
        config: &Config,
        project: &ProjectCfg,
        name: &str,
        parts: CheckParts,
        text: String,
        test_text: String,
        live: &BTreeMap<String, LiveCount>,
    ) -> FlowView {
        let settings = project.flows.get(name).cloned().unwrap_or_default();
        let owner = self.owner(&settings.owner).await;
        let owner_label = match &owner {
            Owner::Present { label, .. } => label.clone(),
            Owner::Gone { name } => name.clone(),
        };
        let workspace = self.live_workspace(config, project, owner).await;
        let declaration = parts
            .checked
            .facts
            .as_ref()
            .and_then(|facts| facts.declaration.clone());
        let settled = parts.settled;
        let report = parts.finish(&flow_file(name), &workspace);
        FlowView {
            project: project.id.clone(),
            name: name.to_owned(),
            approval: approval_state(project.flow_approval, &settings),
            settings,
            owner: owner_label,
            live: live.get(name).copied().unwrap_or_default(),
            report,
            text,
            test_text,
            settled,
            declaration,
            // Set by the caller, which holds the project's files.
            review_hash: String::new(),
            tests_hash: String::new(),
        }
    }
}

/// The saved flow as a settings change sees it.
struct SavedState {
    /// The saved flow's review hash: what an approval names.
    review_hash: String,
    /// It passes every check, live ones included, and every test.
    valid: bool,
    owner_gone: bool,
    /// False when no child could check it (a busy host): `valid` then says nothing, and what
    /// depends on it waits for a check that ran.
    settled: bool,
}

impl SavedState {
    fn state(&self, project: &ProjectCfg) -> FlowState<'_> {
        FlowState {
            project_requires: project.flow_approval,
            review_hash: &self.review_hash,
            valid: self.valid,
            owner_gone: self.owner_gone,
        }
    }
}

impl Flows {
    /// The saved flow's state, its check run now when none is kept (in a child: never
    /// under the exclusive boundary).
    async fn saved_state(
        &self,
        config: &Config,
        project: &ProjectCfg,
        files: &ProjectFiles,
        name: &str,
    ) -> SavedState {
        let text = files.text(name).unwrap_or_default();
        let parts = self
            .parts(&project.id, files, name, text, files.test_text(name), false)
            .await;
        self.saved_state_with(config, project, files, name, parts)
            .await
    }

    /// The saved flow's state from a check already run (`parts`), finished against
    /// `config`: no child runs.
    async fn saved_state_with(
        &self,
        config: &Config,
        project: &ProjectCfg,
        files: &ProjectFiles,
        name: &str,
        parts: CheckParts,
    ) -> SavedState {
        let text = files.text(name).unwrap_or_default().to_owned();
        let review_hash = files.review_hash(name, &text);
        let live = BTreeMap::new();
        let view = self
            .finish_view(config, project, name, parts, text, String::new(), &live)
            .await;
        let owner_gone = match &view.settings.owner {
            FlowOwner::Agent { id, .. } => !self.agent_exists(id).await,
            FlowOwner::Host => false,
        };
        SavedState {
            review_hash,
            valid: view.report.summary.valid,
            owner_gone,
            settled: view.settled,
        }
    }
}

// The engine's side: what [`FlowCatalog`] serves.
impl Flows {
    /// A saved flow as the engine starts runs of it, as one snapshot: its files and settings
    /// read under the write lock, so a save between them cannot pair one version's mode or
    /// approval with another's code. None when the project or the flow does not exist.
    ///
    /// Its check runs first, outside the lock (in children, kept by its texts): a change
    /// holding the exclusive boundary may be waiting for the lock. Under it the texts are read
    /// again without loads and must be the ones checked, or it prepares again.
    pub(crate) async fn saved(&self, project: &str, flow: &str) -> Result<Option<FlowEntry>> {
        for _ in 0..PREPARE_ATTEMPTS {
            let config = self.config().await;
            let Ok(project) = resolve(&config, project) else {
                return Ok(None);
            };
            let project_id = project.id.clone();
            let files = self.files().read(&project_id).await?;
            let Some(text) = files.text(flow) else {
                return Ok(None);
            };
            let parts = self
                .parts(
                    &project_id,
                    &files,
                    flow,
                    text,
                    files.test_text(flow),
                    false,
                )
                .await;
            let _writes = self.runtime().writes.lock().await;
            if !self.unchanged(&project_id, &files).await? {
                continue;
            }
            let config = self.config().await;
            let Some(project) = find_project(&config, &project_id) else {
                return Ok(None);
            };
            return Ok(Some(
                self.saved_flow_with(&config, project, &files, flow, parts)
                    .await?,
            ));
        }
        Err(FlowError::Unavailable(format!(
            "flow {flow}'s files kept changing while it was read; try again"
        )))
    }

    /// Holds the write lock for a start's commit once `flow` of `project` (an ID) still exists:
    /// a delete checks for live runs and removes the flow under the same lock, so either it
    /// sees the new run or the start sees no flow.
    pub(crate) async fn hold(&self, project: &str, flow: &str) -> Result<Option<Held>> {
        let held = Arc::clone(&self.runtime().writes).lock_owned().await;
        if !valid_flow_name(flow) || !self.files().has_file(project, &flow_file(flow)).await? {
            return Ok(None);
        }
        Ok(Some(Box::new(held)))
    }

    /// Every flow whose runs may start now: mode On or Dry run, its owner present, and
    /// approved where approval is required. Invalid flows are included with `valid` false;
    /// the engine does not start them. A check that could not run makes the whole read an
    /// `Err`, which the engine retries: a flow left out would drop its events and pause its
    /// schedules.
    pub(crate) async fn active(&self) -> Result<Vec<FlowEntry>> {
        let config = self.config().await;
        let mut active = Vec::new();
        for project in &config.projects {
            let candidates: Vec<(&String, &FlowSettingsCfg)> = project
                .flows
                .iter()
                .filter(|(_, settings)| settings.mode != FlowMode::Off)
                .collect();
            if candidates.is_empty() {
                continue;
            }
            let files = match self.files().read(&project.id).await {
                Ok(files) => files,
                // An overfull directory stays so until the user deletes flows: retrying
                // would stall every other project's flows, so its own wait for the fix.
                Err(error) if too_many(&error) => {
                    tracing::warn!("reading active flows: {error:#}");
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            for (name, settings) in candidates {
                if files.text(name).is_none() {
                    continue;
                }
                let approved = settings.mode == FlowMode::DryRun
                    || !access::needs_approval(project.flow_approval, settings)
                    || settings.approved;
                let present = match &settings.owner {
                    FlowOwner::Agent { id, .. } => self.agent_exists(id).await,
                    FlowOwner::Host => true,
                };
                if approved && present {
                    active.push(self.saved_flow(&config, project, &files, name).await?);
                }
            }
        }
        Ok(active)
    }

    /// What a run may do now: the owner it started under, found by stable identity (the
    /// host, or an agent by its ID, whatever it is called now), with that owner's current
    /// permissions narrowed by the limits the run pinned. Never the flow's current owner: a
    /// replaced flow's old runs keep their own. A deleted flow is [`Gone::Flow`]; a departed
    /// owner [`Gone::Owner`]; one whose checked saved version declares no flow is
    /// [`Gone::Undeclared`], never the owner's unnarrowed permissions. A check that could not
    /// run (no free child) is an `Err`: the engine steps the run again later, never fails it
    /// on that.
    pub(crate) async fn run_grant(&self, run: HostRunGrant<'_>) -> Granted {
        let config = self.config().await;
        let Ok(project) = resolve(&config, run.project) else {
            return Ok(Err(Gone::Flow));
        };
        if !valid_flow_name(run.flow) {
            return Ok(Err(Gone::Flow));
        }
        let files = self.files().read(&project.id).await?;
        let Some(text) = files.text(run.flow) else {
            return Ok(Err(Gone::Flow));
        };
        let grant = match self.actor_grant(run.owner).await {
            Ok(grant) => grant,
            Err(gone) => return Ok(Err(gone)),
        };
        // The cached check's declaration: a step reads no other state of the flow.
        let parts = self
            .parts(
                &project.id,
                &files,
                run.flow,
                text,
                files.test_text(run.flow),
                false,
            )
            .await;
        if parts
            .checked
            .facts
            .and_then(|facts| facts.declaration)
            .is_none()
        {
            // Only a check that ran says the flow declares nothing; a busy host says nothing.
            if !parts.settled {
                return Err(unavailable(run.flow));
            }
            return Ok(Err(Gone::Undeclared));
        }
        Ok(Ok(narrowed(run.owner, &grant, run.limits)))
    }

    /// The current grant of a flow owner as a run records it.
    async fn actor_grant(&self, owner: &Actor) -> Result<Grant, Gone> {
        let settings_owner = match owner {
            Actor::Host => FlowOwner::Host,
            Actor::Agent { id, name } => FlowOwner::Agent {
                id: id.clone(),
                name: name.clone(),
            },
            // Runs are owned by the user or an agent; anything else acts as nobody.
            other => return Err(Gone::Owner(other.label())),
        };
        match self.owner(&settings_owner).await {
            Owner::Present { grant, .. } => Ok(grant),
            Owner::Gone { name } => Err(Gone::Owner(name)),
        }
    }

    /// The saved flow as the engine reads it; `Err` when its check could not run, since an
    /// unsettled check would read as an invalid flow the engine refuses to start.
    async fn saved_flow(
        &self,
        config: &Config,
        project: &ProjectCfg,
        files: &ProjectFiles,
        flow: &str,
    ) -> Result<FlowEntry> {
        let text = files.text(flow).unwrap_or_default();
        let parts = self
            .parts(&project.id, files, flow, text, files.test_text(flow), false)
            .await;
        self.saved_flow_with(config, project, files, flow, parts)
            .await
    }

    /// [`Self::saved_flow`] from a check already run (`parts`): no child runs. The
    /// declaration comes with the check it was read in.
    async fn saved_flow_with(
        &self,
        config: &Config,
        project: &ProjectCfg,
        files: &ProjectFiles,
        flow: &str,
        parts: CheckParts,
    ) -> Result<FlowEntry> {
        let live = BTreeMap::new();
        let text = files.text(flow).unwrap_or_default().to_owned();
        let test_text = files.test_text(flow).unwrap_or_default().to_owned();
        let view = self
            .finish_view(config, project, flow, parts, text, test_text, &live)
            .await;
        if !view.settled {
            return Err(unavailable(flow).into());
        }
        let owner = match &view.settings.owner {
            FlowOwner::Host => Actor::Host,
            FlowOwner::Agent { id, name } => Actor::Agent {
                id: id.clone(),
                name: name.clone(),
            },
        };
        // This version's limits over its owner's permissions now; a file that declares no
        // flow grants nothing.
        let grant = match &view.declaration {
            None => Err(Gone::Undeclared),
            Some(declaration) => self
                .actor_grant(&owner)
                .await
                .map(|grant| narrowed(&owner, &grant, &declaration.limits)),
        };
        Ok(FlowEntry {
            project: project.id.clone(),
            name: flow.to_owned(),
            mode: view.settings.mode,
            owner,
            // A file without a declaration is no flow to run (a library, or no `flow(...)`).
            valid: view.report.summary.valid && view.declaration.is_some(),
            sources: files.sources().clone(),
            declaration: view.declaration,
            approval_pending: access::needs_approval(project.flow_approval, &view.settings)
                && !view.settings.approved,
            grant,
        })
    }
}

/// Turns Off each (project, flow, departed owner) the sweep read, where that owner still owns
/// the flow: read before the write lock, a save since may have given it to the user, who keeps
/// it running.
fn turn_off(cfg: &mut Config, gone: &[(String, String, String)]) {
    for (project, name, owner) in gone {
        if let Some(settings) = cfg
            .projects
            .iter_mut()
            .find(|p| p.id == *project)
            .and_then(|p| p.flows.get_mut(name))
            && settings.owner.agent_id() == Some(owner.as_str())
        {
            settings.mode = FlowMode::Off;
        }
    }
}

/// `owner`'s grant narrowed by `limits`: its permissions, and the commands `host.run` may
/// execute by the ownership rule (`engine::host::host_commands`).
fn narrowed(owner: &Actor, grant: &Grant, limits: &LimitsSpec) -> RunGrant {
    let owner_commands: Vec<String> = if grant.every_command {
        Vec::new()
    } else {
        grant.permissions.host_commands.iter().cloned().collect()
    };
    RunGrant {
        permissions: grant.narrow(limits),
        host_commands: host_commands(owner, &owner_commands, &limits.host_commands),
        workers: grant.workers.clone(),
    }
}

/// A read refused for a directory past [`MAX_FILES`].
fn too_many(error: &anyhow::Error) -> bool {
    error.downcast_ref::<TooManyFiles>().is_some()
}

/// A check of `flow` found no free child: no verdict on the flow, so the engine tries again.
fn unavailable(flow: &str) -> anyhow::Error {
    anyhow::Error::new(EvalUnavailable(
        "evaluation unavailable, try again".to_owned(),
    ))
    .context(format!("checking flow {flow}"))
}

/// A store error as the engine reads it, with `what` the read: an unavailable check stays
/// typed (`EvalUnavailable`), so a start answers "try again" (503), never a failure.
fn catalog_error(error: FlowError, what: String) -> anyhow::Error {
    match error {
        FlowError::Unavailable(message) => {
            anyhow::Error::new(EvalUnavailable(message)).context(what)
        }
        FlowError::Internal(error) => error.context(what),
        other => anyhow::anyhow!("{what}: {other}"),
    }
}

/// A check's parts when a child ran it (a limit it hit is a verdict, kept as diagnostics);
/// none ran: unavailable, try again.
fn settled(flow: &str, parts: CheckParts) -> Result<CheckParts> {
    if parts.settled {
        Ok(parts)
    } else {
        Err(unavailable(flow).into())
    }
}

/// The flow store as the engine's [`FlowCatalog`].
pub(crate) struct StoreCatalog(Flows);

impl StoreCatalog {
    pub(crate) fn new(app: &Application) -> Self {
        Self(Flows::new(app))
    }
}

impl FlowCatalog for StoreCatalog {
    fn flow<'a>(
        &'a self,
        project: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Option<FlowEntry>>> {
        Box::pin(async move {
            self.0
                .saved(project, name)
                .await
                .map_err(|error| catalog_error(error, format!("reading flow {name}")))
        })
    }

    fn active_flows(&self) -> BoxFuture<'_, anyhow::Result<Vec<FlowEntry>>> {
        Box::pin(async move {
            self.0
                .active()
                .await
                .map_err(|error| catalog_error(error, "reading the active flows".to_owned()))
        })
    }

    fn hold<'a>(
        &'a self,
        project: &'a str,
        flow: &'a str,
    ) -> BoxFuture<'a, anyhow::Result<Option<Held>>> {
        Box::pin(async move {
            self.0
                .hold(project, flow)
                .await
                .map_err(|error| catalog_error(error, format!("holding flow {flow}")))
        })
    }

    fn grant<'a>(&'a self, run: HostRunGrant<'a>) -> BoxFuture<'a, Granted> {
        Box::pin(self.0.run_grant(run))
    }
}

/// What a check result depends on: the project, the flow's name and texts, and every other
/// file it may load.
fn check_key(
    project: &str,
    files: &ProjectFiles,
    name: &str,
    text: Option<&str>,
    test_text: Option<&str>,
) -> String {
    let others: Vec<(String, String)> = files
        .others(name)
        .iter()
        .map(|(path, text)| (path.clone(), sha256_hex(text)))
        .collect();
    let key = serde_json::json!({
        "project": project,
        "name": name,
        "text": text.map(sha256_hex),
        "tests": test_text.map(sha256_hex),
        "others": others,
    });
    sha256_hex(&key.to_string())
}

/// The saved tests' revision (`FlowSummary.tests_hash`): sha256 of `NAME_test.star`, empty when
/// there is none.
pub(crate) fn tests_hash(tests: Option<&str>) -> String {
    tests.map(sha256_hex).unwrap_or_default()
}

/// A project by ID or name (ID first).
pub(crate) fn find_project<'a>(config: &'a Config, project: &str) -> Option<&'a ProjectCfg> {
    config
        .projects
        .iter()
        .find(|p| p.id == project)
        .or_else(|| config.project(project))
}

fn resolve<'a>(config: &'a Config, project: &str) -> Result<&'a ProjectCfg> {
    find_project(config, project)
        .ok_or_else(|| FlowError::NotFound(format!("Unknown project `{project}`.")))
}

fn project_mut<'a>(config: &'a mut Config, id: &str) -> anyhow::Result<&'a mut ProjectCfg> {
    config
        .projects
        .iter_mut()
        .find(|p| p.id == id)
        .context("the project no longer exists")
}

fn valid_name(name: &str) -> Result<()> {
    if valid_flow_name(name) {
        Ok(())
    } else {
        Err(Refusal::Invalid(
            "Flow names are file stems: lowercase letters, digits, `_` and `-`, starting with a letter or digit and not ending in `_test`."
                .to_owned(),
        )
        .into())
    }
}

fn no_flow(name: &str) -> FlowError {
    FlowError::NotFound(format!("No flow `{name}`."))
}

#[cfg(test)]
#[path = "flows_tests.rs"]
mod tests;
