//! The flow store's files (SW-690 M2): each project's flows in
//! `<CONFIG>/flows/<project-id>/` as `<name>.star` with tests in `<name>_test.star`, read the
//! way the Library reads its catalog. This module owns reading a project's files, the
//! revision that tells an edit on disk (path, size and modification time of every file, like
//! `config::catalog::revision`), the change plans a save commits through the configuration
//! transaction (one recovery journal with the project's flow settings,
//! `storage::transaction`), and the copies of every text in `flows.sqlite3` `sources` by hash,
//! so runs replay the version they pinned.
//!
//! Policy (who saves, approval, modes) is `application::flows`'; the schema is
//! `flows::store`'s. `load()` resolves among the files of one project directory only: a
//! [`Sources`] map holds nothing else, and only plain files named like flows are read.
//!
//! What each file loads (for review hashes and loaders) is read in a `flows-eval` child
//! (`engine::isolate::loads_isolated`), kept by text hash: the daemon never parses flow text,
//! whose nesting could overflow its stack.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use starlark::syntax::AstModule;

use super::api::dialect;
use super::engine::evaluate::Sources;
#[cfg(test)]
use super::engine::isolate::EvalUnavailable;
use super::engine::isolate::{Kept, loads_isolated};
use super::engine::runs;
use super::engine::runs::put_source;
use crate::config::valid_flow_name;
use crate::digest::sha256_hex;
use crate::storage::target::Target;
use crate::storage::transaction::{Change, Mutation};

/// The flow directory under the configuration root.
pub(crate) const DIRECTORY: &str = "flows";

/// Largest flow or test file the daemon saves or reads (bytes). A run's whole request to its
/// evaluation child is capped at `engine::MAX_REQUEST_BYTES`.
pub(crate) const MAX_FILE_BYTES: usize = 1 << 20;

/// Files read from one project directory, by more than this, are refused (a flow `load()`s
/// among them; a directory this full is not a set of flows). Saves keep a directory within it;
/// one grown past it on disk reads as [`TooManyFiles`], and deleting flows recovers it.
pub(crate) const MAX_FILES: usize = 1000;

/// A project directory holds more than [`MAX_FILES`] flow files: no read of it is whole.
#[derive(Debug)]
pub(crate) struct TooManyFiles(pub(crate) PathBuf);

impl std::fmt::Display for TooManyFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} holds more than {MAX_FILES} flow files; delete flows to read it again",
            self.0.display()
        )
    }
}

impl std::error::Error for TooManyFiles {}

/// `deliver` → `deliver.star`.
pub(crate) fn flow_file(name: &str) -> String {
    format!("{name}.star")
}

/// `deliver` → `deliver_test.star`.
pub(crate) fn test_file(name: &str) -> String {
    format!("{name}_test.star")
}

/// What a file name in a flow directory is: a flow (`NAME.star`) or its tests
/// (`NAME_test.star`). Anything else is not read.
#[derive(Clone, Debug, PartialEq, Eq)]
enum FileKind {
    Flow(String),
    Test(String),
}

fn kind_of(file: &str) -> Option<FileKind> {
    let stem = file.strip_suffix(".star")?;
    if let Some(name) = stem.strip_suffix("_test")
        && valid_flow_name(name)
    {
        return Some(FileKind::Test(name.to_owned()));
    }
    valid_flow_name(stem).then(|| FileKind::Flow(stem.to_owned()))
}

/// One project's flow files as they are on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectFiles {
    /// Flow texts by file name (`deliver.star`): what `load()` resolves among.
    flows: Sources,
    /// Test texts by flow name.
    tests: BTreeMap<String, String>,
    /// Flow and test files on disk, those too large or not UTF-8 to read included: what
    /// [`MAX_FILES`] counts.
    on_disk: usize,
    /// What each known text loads, by the text's hash ([`parse_loads`], read in a child):
    /// every flow file's, and any other text a reader asked for ([`FlowFiles::learn`]).
    loads: BTreeMap<String, Loads>,
}

/// The paths a text `load()`s; None when it does not parse (or its child stopped on it).
pub(crate) type Loads = Option<BTreeSet<String>>;

impl ProjectFiles {
    /// Flow names, sorted.
    pub(crate) fn names(&self) -> Vec<String> {
        self.flows
            .keys()
            .filter_map(|file| file.strip_suffix(".star"))
            .map(str::to_owned)
            .collect()
    }

    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        self.flows.get(&flow_file(name)).map(String::as_str)
    }

    /// Flow and test files the directory holds, as [`MAX_FILES`] counts them.
    pub(crate) fn on_disk(&self) -> usize {
        self.on_disk
    }

    pub(crate) fn test_text(&self, name: &str) -> Option<&str> {
        self.tests.get(name).map(String::as_str)
    }

    /// Every flow file by name, for `load()`.
    pub(crate) fn sources(&self) -> &Sources {
        &self.flows
    }

    /// The flow files `name` may load: every other flow file of the project.
    pub(crate) fn others(&self, name: &str) -> Sources {
        let own = flow_file(name);
        self.flows
            .iter()
            .filter(|(file, _)| **file != own)
            .map(|(file, text)| (file.clone(), text.clone()))
            .collect()
    }

    /// What an approval of `name` covers, with `text` as its entry (the saved one, or a
    /// pinned version): sha256 over the path and text hash of the entry and every file it
    /// loads, transitively, one `PATH\0HASH\n` line each in path order. A file that does not
    /// parse counts as loading every other file; a load of a file that does not exist counts
    /// as `missing`, so creating it changes the hash too.
    pub(crate) fn review_hash(&self, name: &str, text: &str) -> String {
        let mut lines = String::new();
        for (file, text) in self.covered(name, text) {
            let hash = text.map_or_else(|| "missing".to_owned(), sha256_hex);
            lines.push_str(&file);
            lines.push('\0');
            lines.push_str(&hash);
            lines.push('\n');
        }
        sha256_hex(&lines)
    }

    /// The files `name` loads, transitively, with `text` as its entry, by path.
    pub(crate) fn loaded(&self, name: &str, text: &str) -> Sources {
        let entry = flow_file(name);
        self.covered(name, text)
            .into_iter()
            .filter(|(file, _)| *file != entry)
            .filter_map(|(file, text)| Some((file, text?.to_owned())))
            .collect()
    }

    /// The other flows whose files the saved `name` loads, transitively, as approval sees
    /// them ([`Self::review_hash`]).
    pub(crate) fn loaded_flows(&self, name: &str) -> Vec<String> {
        self.loaded_flows_of(name, self.text(name).unwrap_or_default())
    }

    /// [`Self::loaded_flows`] with `text` as the entry (the saved one, or a pinned version).
    pub(crate) fn loaded_flows_of(&self, name: &str, text: &str) -> Vec<String> {
        self.loaded(name, text)
            .keys()
            .filter_map(|file| file.strip_suffix(".star"))
            .map(str::to_owned)
            .collect()
    }

    /// The other flows whose files the saved `name` really loads, transitively: what an
    /// approval of it may approve. Unlike [`Self::loaded_flows`] it never guesses: `Err` names
    /// the first file it reaches that does not parse, whose loads are unknown.
    pub(crate) fn resolved_loads(&self, name: &str) -> Result<Vec<String>, String> {
        let entry = flow_file(name);
        let mut seen = BTreeSet::new();
        let mut resolved = Vec::new();
        let mut pending = vec![entry.clone()];
        while let Some(file) = pending.pop() {
            // A file that does not exist loads nothing, and there is nothing to approve in it.
            let Some(text) = self.flows.get(&file) else {
                continue;
            };
            if !seen.insert(file.clone()) {
                continue;
            }
            let Some(loads) = self.loads_of(text) else {
                return Err(file);
            };
            pending.extend(loads.iter().cloned());
            if file != entry {
                resolved.extend(file.strip_suffix(".star").map(str::to_owned));
            }
        }
        Ok(resolved)
    }

    /// The entry and every file it loads, transitively, with their texts (None: missing).
    fn covered<'t>(&'t self, name: &str, text: &'t str) -> BTreeMap<String, Option<&'t str>> {
        let entry = flow_file(name);
        let text_of = |file: &str| {
            if file == entry {
                Some(text)
            } else {
                self.flows.get(file).map(String::as_str)
            }
        };
        let mut covered: BTreeSet<String> = BTreeSet::new();
        let mut pending = vec![entry.clone()];
        while let Some(file) = pending.pop() {
            if !covered.insert(file.clone()) {
                continue;
            }
            let Some(source) = text_of(&file) else {
                continue;
            };
            match self.loads_of(source) {
                Some(loads) => pending.extend(loads.iter().cloned()),
                None => pending.extend(self.flows.keys().cloned()),
            }
        }
        covered
            .into_iter()
            .map(|file| {
                let text = text_of(&file);
                (file, text)
            })
            .collect()
    }

    /// Flows (other than `name`) that load `name.star`, directly or through other files. A
    /// file that does not parse, or that loads a file that is gone, counts as loading every
    /// other file: what it reaches is unknown, and fixing it or restoring the missing file
    /// would otherwise run what changed under it unreviewed.
    pub(crate) fn loaders_of(&self, name: &str) -> Vec<String> {
        // None: does not parse.
        let loads: BTreeMap<&str, Option<&BTreeSet<String>>> = self
            .flows
            .iter()
            .map(|(file, text)| (file.as_str(), self.loads_of(text)))
            .collect();
        let target = flow_file(name);
        let mut found = BTreeSet::from([target.clone()]);
        // Grow the set of files whose loads reach the target until it stops changing.
        loop {
            let before = found.len();
            for (file, loaded) in &loads {
                let reaches = loaded.as_ref().is_none_or(|loaded| {
                    loaded
                        .iter()
                        .any(|path| found.contains(path) || !self.flows.contains_key(path))
                });
                if reaches {
                    found.insert((*file).to_owned());
                }
            }
            if found.len() == before {
                break;
            }
        }
        found.remove(&target);
        found
            .iter()
            .filter_map(|file| file.strip_suffix(".star"))
            .map(str::to_owned)
            .collect()
    }

    /// What `text` loads, as its child read it; a text never read counts as not parsing
    /// (loading every file), the reading that hides nothing.
    fn loads_of(&self, text: &str) -> Option<&BTreeSet<String>> {
        self.loads.get(&sha256_hex(text)).and_then(Option::as_ref)
    }

    /// These files as a save of `name` leaves them: its text, and its tests replaced (`Some`),
    /// deleted (`Some("")`) or kept (`None`). What is loaded stays as learned: learn the new
    /// text first ([`FlowFiles::learn`]).
    pub(crate) fn saved(&self, name: &str, text: &str, tests: Option<&str>) -> Self {
        let mut saved = self.clone();
        let before = usize::from(saved.flows.contains_key(&flow_file(name)))
            + usize::from(saved.tests.contains_key(name));
        saved.flows.insert(flow_file(name), text.to_owned());
        match tests {
            None => {}
            Some("") => {
                saved.tests.remove(name);
            }
            Some(tests) => {
                saved.tests.insert(name.to_owned(), tests.to_owned());
            }
        }
        let after = 1 + usize::from(saved.tests.contains_key(name));
        saved.on_disk = (saved.on_disk + after).saturating_sub(before);
        saved
    }

    /// Whether `other` holds the same flow and test texts (loads aside): nothing was written
    /// between the two reads.
    pub(crate) fn same_texts(&self, other: &ProjectFiles) -> bool {
        self.flows == other.flows && self.tests == other.tests && self.on_disk == other.on_disk
    }

    /// Texts whose loads are not yet known.
    fn unknown<'t>(&self, texts: impl IntoIterator<Item = (&'t String, &'t String)>) -> Sources {
        texts
            .into_iter()
            .filter(|(_, text)| !self.loads.contains_key(&sha256_hex(text)))
            .map(|(path, text)| (path.clone(), text.clone()))
            .collect()
    }

    /// Learns these texts' loads in-process, for tests that build files by hand.
    #[cfg(test)]
    pub(crate) fn knowing(mut self, texts: &[&str]) -> Self {
        for text in texts {
            self.loads
                .insert(sha256_hex(text), parse_loads("test.star", text));
        }
        self
    }

    #[cfg(test)]
    pub(crate) fn with(flows: &[(&str, &str)], tests: &[(&str, &str)]) -> Self {
        let texts: Vec<&str> = flows.iter().map(|(_, text)| *text).collect();
        Self {
            flows: flows
                .iter()
                .map(|(name, text)| (flow_file(name), (*text).to_owned()))
                .collect(),
            tests: tests
                .iter()
                .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
                .collect(),
            on_disk: flows.len() + tests.len(),
            loads: BTreeMap::new(),
        }
        .knowing(&texts)
    }
}

/// The paths `text` (as `file`) `load()`s; None when it does not parse. Parsing runs no flow
/// code, but its recursion follows the text's nesting: only `flows-eval` children (and tests)
/// call this.
pub(crate) fn parse_loads(file: &str, text: &str) -> Loads {
    AstModule::parse(file, text.to_owned(), &dialect())
        .ok()
        .map(|ast| {
            ast.loads()
                .iter()
                .map(|load| load.module_id.to_owned())
                .collect()
        })
}

/// Path, size and modification time of every flow file, by project ID. Membership and each
/// file's stamp take part, so an edit, an addition and a removal all change it.
pub(crate) type Revision = BTreeMap<String, Vec<(String, u64, std::time::SystemTime)>>;

/// Flow files on disk and their copies in `flows.sqlite3`.
#[derive(Clone)]
pub(crate) struct FlowFiles {
    /// `<CONFIG>`.
    config: PathBuf,
    /// `flows.sqlite3`, opened on first use.
    db_path: PathBuf,
    db: SharedDb,
    /// Test hook: texts whose loads are not yet known find no free child, as on a busy host.
    #[cfg(test)]
    unavailable: bool,
}

/// One lazily opened `flows.sqlite3` connection.
pub(crate) type SharedDb = Arc<Mutex<Option<Connection>>>;

impl FlowFiles {
    /// The files under `config` (`<CONFIG>`), with copies in `db_path` through `db`, the
    /// connection shared by every `FlowFiles` of the daemon.
    pub(crate) fn new(config: PathBuf, db_path: PathBuf, db: SharedDb) -> Self {
        Self {
            config,
            db_path,
            db,
            #[cfg(test)]
            unavailable: false,
        }
    }

    /// Test hook: with `unavailable`, texts whose loads are not yet known find no free child.
    #[cfg(test)]
    pub(crate) fn busy(self, unavailable: bool) -> Self {
        Self {
            unavailable,
            ..self
        }
    }

    /// The loads of `texts` ([`learned`]), through the test hook.
    async fn learned(&self, texts: &Sources) -> Result<BTreeMap<String, Loads>> {
        #[cfg(test)]
        if self.unavailable {
            let known = KNOWN_LOADS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if texts
                .values()
                .any(|text| !known.contains_key(&sha256_hex(text)))
            {
                return Err(anyhow::Error::new(EvalUnavailable(
                    "no free evaluation slot".to_owned(),
                ))
                .context("reading flow files' loads"));
            }
        }
        learned(texts).await
    }

    pub(crate) fn project_dir(&self, project: &str) -> PathBuf {
        self.config.join(DIRECTORY).join(project)
    }

    /// The project's flow files. A missing directory is a project without flows.
    pub(crate) async fn read(&self, project: &str) -> Result<ProjectFiles> {
        let mut files = self.read_texts(project).await?;
        let unknown = files.unknown(&files.flows);
        files.loads = self.learned(&unknown).await?;
        Ok(files)
    }

    /// The project's flow and test texts alone, their loads not read: no evaluation child
    /// runs. For revalidating, under a lock, files read and learned before it
    /// ([`ProjectFiles::same_texts`]).
    pub(crate) async fn read_texts(&self, project: &str) -> Result<ProjectFiles> {
        let dir = self.project_dir(project);
        tokio::task::spawn_blocking(move || read_dir(&dir))
            .await
            .context("reading flow files stopped")?
    }

    /// Learns what `text` (a version other than the saved one, such as a pinned one) loads,
    /// so [`ProjectFiles::review_hash`] covers it as it does the saved files.
    pub(crate) async fn learn(
        &self,
        files: &mut ProjectFiles,
        path: &str,
        text: &str,
    ) -> Result<()> {
        let unknown = files.unknown([(&path.to_owned(), &text.to_owned())]);
        if !unknown.is_empty() {
            let mut learned = self.learned(&unknown).await?;
            files.loads.append(&mut learned);
        }
        Ok(())
    }

    /// Whether `file` of `project` is on disk as a plain file, as [`Self::read`] would find it.
    /// Reads no directory listing, so it answers in a directory past [`MAX_FILES`] too.
    pub(crate) async fn has_file(&self, project: &str, file: &str) -> Result<bool> {
        let path = self.project_dir(project).join(file);
        tokio::task::spawn_blocking(move || match std::fs::symlink_metadata(&path) {
            Ok(metadata) => Ok(metadata.is_file()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
        })
        .await
        .context("reading a flow file stopped")?
    }

    /// The stamps of every project's flow files.
    pub(crate) async fn revision(&self) -> Result<Revision> {
        let root = self.config.join(DIRECTORY);
        tokio::task::spawn_blocking(move || revision(&root))
            .await
            .context("reading flow file stamps stopped")?
    }

    /// Writes `text` as `file` of `project`, replacing what is there.
    pub(crate) fn write(project: &str, file: &str, text: &str) -> Change {
        Change {
            target: target(project, file),
            mutation: Mutation::Replace(text.to_owned()),
        }
    }

    /// Creates `file`; the commit fails if it appeared meanwhile.
    pub(crate) fn create(project: &str, file: &str, text: &str) -> Change {
        Change {
            target: target(project, file),
            mutation: Mutation::Create(text.to_owned()),
        }
    }

    /// Removes `file` (nothing when it is already gone).
    pub(crate) fn retire(project: &str, file: &str) -> Change {
        Change {
            target: target(project, file),
            mutation: Mutation::Retire,
        }
    }

    // ── Sources ──

    /// Keeps `text` of `file` in `sources` and returns its hash.
    pub(crate) async fn keep_source(
        &self,
        project: &str,
        file: &str,
        text: &str,
    ) -> Result<String> {
        let (project, file, text) = (project.to_owned(), file.to_owned(), text.to_owned());
        self.with_db(move |db| put_source(db, &project, &file, &text, crate::clock::unix_ms()))
            .await
    }

    /// A kept version of `file` in `project` by hash; None when the store does not have it, or
    /// nothing ties it to that file. `sources` keeps one row per text (the first file to keep
    /// it), so identical text elsewhere is found by hash and then allowed when its row is this
    /// file's or a run of this project pinned it as this file: the entry of a run of this
    /// flow, or a load of any run.
    pub(crate) async fn kept_source(
        &self,
        project: &str,
        file: &str,
        hash: &str,
    ) -> Result<Option<String>> {
        let flow = file.strip_suffix(".star").unwrap_or(file).to_owned();
        let (project, file, hash) = (project.to_owned(), file.to_owned(), hash.to_owned());
        self.with_db(move |db| {
            db.query_row(
                "SELECT text FROM sources WHERE hash = ?1 AND (
                     (project = ?2 AND path = ?3)
                     OR EXISTS (SELECT 1 FROM runs WHERE runs.project = ?2 AND (
                         (runs.flow = ?4 AND runs.entry = ?1)
                         OR EXISTS (SELECT 1 FROM json_each(runs.loads)
                                    WHERE json_each.key = ?3 AND json_each.value = ?1))))",
                params![hash, project, file, flow],
                |row| row.get(0),
            )
            .optional()
            .context("reading a kept flow source")
        })
        .await
    }

    // ── Runs, read only (the engine owns them) ──

    /// The files a run of `flow` in `project` pinned, the entry included, their loads learned.
    /// None when there is no such run or the store no longer has one of them.
    pub(crate) async fn run_files(
        &self,
        project: &str,
        flow: &str,
        run: &str,
    ) -> Result<Option<ProjectFiles>> {
        let (project, flow, run) = (project.to_owned(), flow.to_owned(), run.to_owned());
        let pinned = self
            .with_db(move |db| {
                let Some(row) = runs::load_run(db, &run)? else {
                    return Ok(None);
                };
                if row.project != project || row.flow != flow {
                    return Ok(None);
                }
                let mut flows = Sources::new();
                let entry = (flow_file(&flow), row.entry);
                for (path, hash) in row.loads.into_iter().chain([entry]) {
                    let Some(text) = runs::load_source(db, &hash)? else {
                        return Ok(None);
                    };
                    flows.insert(path, text);
                }
                Ok(Some(flows))
            })
            .await?;
        let Some(flows) = pinned else {
            return Ok(None);
        };
        let mut files = ProjectFiles {
            on_disk: flows.len(),
            flows,
            ..ProjectFiles::default()
        };
        let unknown = files.unknown(&files.flows);
        files.loads = self.learned(&unknown).await?;
        Ok(Some(files))
    }

    /// Live runs of the project's flows: per flow, how many, and how many wait on you: on a
    /// decision, or on retry or skip of an interrupted call.
    pub(crate) async fn live_counts(&self, project: &str) -> Result<BTreeMap<String, LiveCount>> {
        let project = project.to_owned();
        self.with_db(move |db| {
            let mut statement = db.prepare(
                "SELECT flow, status FROM runs WHERE project = ?1
                     AND status NOT IN ('done', 'failed', 'cancelled')",
            )?;
            let mut counts: BTreeMap<String, LiveCount> = BTreeMap::new();
            let rows = statement.query_map([project], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (flow, status) = row?;
                let count = counts.entry(flow).or_default();
                count.live += 1;
                if status == "needs_you" || status == "uncertain" {
                    count.needs_you += 1;
                }
            }
            Ok(counts)
        })
        .await
    }

    /// One live run of the flow, the oldest, if any.
    pub(crate) async fn a_live_run(&self, project: &str, flow: &str) -> Result<Option<String>> {
        let (project, flow) = (project.to_owned(), flow.to_owned());
        self.with_db(move |db| {
            db.query_row(
                "SELECT id FROM runs WHERE project = ?1 AND flow = ?2
                     AND status NOT IN ('done', 'failed', 'cancelled')
                     ORDER BY started_ms, id LIMIT 1",
                params![project, flow],
                |row| row.get(0),
            )
            .optional()
            .context("reading live runs")
        })
        .await
    }

    /// Runs `work` on the blocking pool with the connection, opening it first if needed.
    async fn with_db<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.db.clone();
        let path = self.db_path.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = db.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.is_none() {
                *guard = Some(super::store::open(&path)?);
            }
            let connection = guard
                .as_ref()
                .context("flows database connection is missing")?;
            work(connection)
        })
        .await
        .context("flows database work stopped")?
    }
}

/// Live runs of one flow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LiveCount {
    pub(crate) live: u32,
    pub(crate) needs_you: u32,
}

/// Texts' loads kept by text hash across reads: a file is read in a child once per version.
static KNOWN_LOADS: std::sync::LazyLock<Mutex<BTreeMap<String, Kept<Loads>>>> =
    std::sync::LazyLock::new(|| Mutex::new(BTreeMap::new()));

/// Texts kept at most; past it the cache starts over.
const MAX_KNOWN_LOADS: usize = 4096;

/// The loads of every text in `texts` (by text hash): kept ones, the rest read in a child. One
/// whose child ran out of time is read again after a while ([`Kept`]).
/// A child that could not run is an error to retry: guessing would move review hashes.
async fn learned(texts: &Sources) -> Result<BTreeMap<String, Loads>> {
    let mut found = BTreeMap::new();
    let mut missing = Sources::new();
    let now = Instant::now();
    {
        let known = KNOWN_LOADS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (path, text) in texts {
            let hash = sha256_hex(text);
            match known.get(&hash).and_then(|kept| kept.get(now)) {
                Some(loads) => {
                    found.insert(hash, loads.clone());
                }
                None => {
                    missing.insert(path.clone(), text.clone());
                }
            }
        }
    }
    if missing.is_empty() {
        return Ok(found);
    }
    let read = loads_isolated(&missing)
        .await
        // Kept typed, so the routes answer it as unavailable (503), not as a failure.
        .map_err(|unavailable| {
            anyhow::Error::new(unavailable).context("reading flow files' loads")
        })?;
    let mut known = KNOWN_LOADS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (path, loads) in read.loads {
        if let Some(text) = missing.get(&path) {
            let hash = sha256_hex(text);
            let timed_out = read.timed_out.contains(&path);
            if known.len() >= MAX_KNOWN_LOADS && !known.contains_key(&hash) {
                known.clear();
            }
            let kept = Kept::next(known.remove(&hash), loads, timed_out, Instant::now());
            found.insert(hash.clone(), kept.result().clone());
            known.insert(hash, kept);
        }
    }
    Ok(found)
}

fn target(project: &str, file: &str) -> Target {
    Target::Config(Path::new(DIRECTORY).join(project).join(file))
}

/// Plain files named like flows, each at most [`MAX_FILE_BYTES`]. Links and other entries are
/// skipped: a flow directory holds only what the daemon (or the user) wrote there.
fn read_dir(dir: &Path) -> Result<ProjectFiles> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ProjectFiles::default());
        }
        Err(error) => return Err(error).with_context(|| format!("reading {}", dir.display())),
    };
    let mut files = ProjectFiles::default();
    let mut count = 0usize;
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        let Some(kind) = entry.file_name().to_str().and_then(kind_of) else {
            continue;
        };
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        if !metadata.is_file() {
            continue;
        }
        count += 1;
        if count > MAX_FILES {
            return Err(TooManyFiles(dir.to_owned()).into());
        }
        files.on_disk = count;
        if usize::try_from(metadata.len()).map_or(true, |len| len > MAX_FILE_BYTES) {
            tracing::warn!(
                "skipping flow file {}: larger than {} KiB",
                path.display(),
                MAX_FILE_BYTES >> 10
            );
            continue;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            // Removed since the listing: it is not part of the project any more.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                tracing::warn!("skipping flow file {}: not UTF-8", path.display());
                continue;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", path.display()));
            }
        };
        match kind {
            FileKind::Flow(name) => {
                files.flows.insert(flow_file(&name), text);
            }
            FileKind::Test(name) => {
                files.tests.insert(name, text);
            }
        }
    }
    Ok(files)
}

fn revision(root: &Path) -> Result<Revision> {
    let projects = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Revision::new()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", root.display())),
    };
    let mut revision = Revision::new();
    for project in projects {
        let project = project?;
        let Some(id) = project
            .file_name()
            .to_str()
            .filter(|id| crate::storage_id::valid(id))
            .map(str::to_owned)
        else {
            continue;
        };
        if !project.file_type()?.is_dir() {
            continue;
        }
        let mut stamps = Vec::new();
        let entries = match std::fs::read_dir(project.path()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            let Some(file) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if kind_of(&file).is_none() {
                continue;
            }
            let metadata = match std::fs::symlink_metadata(entry.path()) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            if metadata.is_file() {
                stamps.push((file, metadata.len(), metadata.modified()?));
            }
        }
        stamps.sort();
        revision.insert(id, stamps);
    }
    Ok(revision)
}

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
