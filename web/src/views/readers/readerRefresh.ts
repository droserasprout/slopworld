//! Keep open readers on their files. The daemon reports changes to files it can watch;
//! the others are checked every five seconds, and those every minute. One request at a
//! time, so many pinned readers cannot crowd out browsing.
//! A file that is gone closes its reader; a changed stamp reloads it in place. An editor is
//! told of both and decides for itself, since it may hold a draft. Diffs are left alone.

import type { AppContext } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import { WATCHED_POLL_MS } from "../../hub/fileWatches";
import { Value } from "../../hub/value";
import { visiblePoll } from "../../platform/pageVisibility";
import { findPane, groups, type PaneRef } from "../../workspace/layout";

const INTERVAL_MS = 5000;

/** Bumped per pane when its file changed; the reader reloads on it, an editor also when the file is gone. */
export const readerRevisions = new Value<ReadonlyMap<string, number>>(new Map());

interface Watch {
  readonly path: string;
  readonly release: () => void;
}

interface Probe {
  readonly paneId: string;
  /** The pane and what it showed at sampling; a later probe result for another identity is dropped. */
  readonly identity: string;
  readonly target: FileTarget;
  readonly editor: boolean;
}

/** The stamp of an editor's file that is gone. */
const GONE = "gone";

const identityOf = (pane: PaneRef) =>
  JSON.stringify([pane.id, pane.view, pane.props.scope, pane.props.path, pane.props.intent]);

function probes(app: AppContext): Probe[] {
  const layout = app.workspace.layout.get();
  if (!layout) return [];
  const scopes = app.services.projects.knownScopes.get();
  const found: Probe[] = [];
  for (const { panes } of groups(layout)) {
    for (const pane of panes) {
      const editor = pane.view === "code" && pane.props.intent === "edit";
      if (pane.view !== "reader" && !editor && !(pane.view === "code" && pane.props.intent === "view")) continue;
      const scope = scopes.find(({ key }) => key === pane.props.scope);
      if (!scope || !pane.props.path) continue;
      found.push({
        paneId: pane.id,
        identity: identityOf(pane),
        target: { scope, path: pane.props.path },
        editor,
      });
    }
  }
  return found;
}

export function watchReaderFiles(app: AppContext): () => void {
  // Stamps by pane identity: a failed check keeps the last one.
  const stamps = new Map<string, string>();
  const checkedAt = new Map<string, number>();
  const watches = new Map<string, Watch>();
  let checking = false;
  /** A file changed while a sweep was under way. */
  let again = false;

  const current = (probe: Probe): PaneRef | undefined => {
    const layout = app.workspace.layout.get();
    const pane = layout ? findPane(layout, probe.paneId)?.pane : undefined;
    return pane && identityOf(pane) === probe.identity ? pane : undefined;
  };

  async function check(probe: Probe): Promise<void> {
    const generation = app.hub.generation;
    checkedAt.set(probe.identity, Date.now());
    let result: { isFile: boolean; stamp: string };
    try {
      result = await app.services.files.stat(probe.target);
    } catch {
      checkedAt.delete(probe.identity);
      return;
    }
    if (generation !== app.hub.generation || !current(probe)) return;
    if (!result.isFile && !probe.editor) {
      stamps.delete(probe.identity);
      app.workspace.close(probe.paneId);
      return;
    }
    const stamp = result.isFile ? result.stamp : GONE;
    if (!stamp) return;
    const previous = stamps.get(probe.identity);
    stamps.set(probe.identity, stamp);
    // The first check sets a reader's baseline. An editor's file may have changed since it was
    // read, and nothing later would tell, so the first check has the editor compare.
    if (previous === undefined ? !probe.editor : previous === stamp) return;
    const next = new Map(readerRevisions.get());
    next.set(probe.paneId, (next.get(probe.paneId) ?? 0) + 1);
    readerRevisions.set(next);
  }

  /** Follow each open reader's file at its current host path. */
  function watchFiles(list: readonly Probe[]): void {
    const { files } = app.services;
    const live = new Map(list.map((probe) => [probe.identity, files.hostPath(probe.target)]));
    for (const [identity, { path, release }] of watches) {
      if (live.get(identity) === path) continue;
      release();
      watches.delete(identity);
    }
    for (const [identity, path] of live) {
      if (!path || watches.has(identity)) continue;
      const release = files.watches.watch("file", path, () => {
        checkedAt.delete(identity);
        run();
      });
      watches.set(identity, { path, release });
    }
    for (const held of [stamps, checkedAt])
      for (const identity of held.keys()) if (!live.has(identity)) held.delete(identity);
  }

  function due({ identity }: Probe): boolean {
    const watch = watches.get(identity);
    const at = checkedAt.get(identity);
    if (at === undefined || !watch || !app.services.files.watches.watched("file", watch.path)) return true;
    return Date.now() - at >= WATCHED_POLL_MS;
  }

  async function sweep(): Promise<void> {
    const list = probes(app);
    watchFiles(list);
    const layout = app.workspace.layout.get();
    const revisions = readerRevisions.get();
    const open = [...revisions.keys()].filter((paneId) => layout && findPane(layout, paneId));
    if (open.length < revisions.size)
      readerRevisions.set(new Map(open.map((paneId) => [paneId, revisions.get(paneId)!])));
    for (const probe of list) {
      if (!app.hub.connected) return;
      if (due(probe)) await check(probe);
    }
  }

  function run(): void {
    if (!app.hub.connected) return;
    if (checking) {
      again = true;
      return;
    }
    checking = true;
    void sweep().finally(() => {
      checking = false;
      if (!again) return;
      again = false;
      run();
    });
  }

  const stop = visiblePoll(app.hub.page, INTERVAL_MS, run);
  return () => {
    stop();
    again = false;
    for (const { release } of watches.values()) release();
    watches.clear();
  };
}
