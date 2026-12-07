//! Keep open readers on their files. Every five seconds each open reader's file
//! is checked, one request at a time so many pinned readers cannot crowd out browsing.
//! A file that is gone closes its reader; a changed stamp reloads it in place.
//! Editors and diffs are left alone.

import type { AppContext } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import { Value } from "../../hub/value";
import { visiblePoll } from "../../platform/pageVisibility";
import { findPane, groups, type PaneRef } from "../../workspace/layout";

const INTERVAL_MS = 5000;

/** Bumped per pane when its file changed; the reader reloads on it. */
export const readerRevisions = new Value<ReadonlyMap<string, number>>(new Map());

interface Probe {
  readonly paneId: string;
  /** Pane identity at sampling; a later probe result for another identity is dropped. */
  readonly identity: string;
  readonly target: FileTarget;
}

const identityOf = (pane: PaneRef) => JSON.stringify([pane.view, pane.props.scope, pane.props.path, pane.props.intent]);

function probes(app: AppContext): Probe[] {
  const layout = app.workspace.layout.get();
  if (!layout) return [];
  const scopes = app.services.projects.knownScopes.get();
  const found: Probe[] = [];
  for (const { panes } of groups(layout)) {
    for (const pane of panes) {
      if (pane.view !== "reader" && !(pane.view === "code" && pane.props.intent === "view")) continue;
      const scope = scopes.find(({ key }) => key === pane.props.scope);
      if (!scope || !pane.props.path) continue;
      found.push({
        paneId: pane.id,
        identity: identityOf(pane),
        target: { scope, path: pane.props.path },
      });
    }
  }
  return found;
}

export function watchReaderFiles(app: AppContext): () => void {
  // Stamps by pane identity: the first check sets the baseline, a failed one keeps it.
  const stamps = new Map<string, string>();
  let checking = false;

  const current = (probe: Probe): PaneRef | undefined => {
    const layout = app.workspace.layout.get();
    const pane = layout ? findPane(layout, probe.paneId)?.pane : undefined;
    return pane && identityOf(pane) === probe.identity ? pane : undefined;
  };

  async function check(probe: Probe): Promise<void> {
    const generation = app.hub.generation;
    let result: { isFile: boolean; stamp: string };
    try {
      result = await app.services.files.stat(probe.target);
    } catch {
      return;
    }
    if (generation !== app.hub.generation || !current(probe)) return;
    if (!result.isFile) {
      stamps.delete(probe.identity);
      app.workspace.close(probe.paneId);
      return;
    }
    if (!result.stamp) return;
    const previous = stamps.get(probe.identity);
    stamps.set(probe.identity, result.stamp);
    if (previous === undefined || previous === result.stamp) return;
    const next = new Map(readerRevisions.get());
    next.set(probe.paneId, (next.get(probe.paneId) ?? 0) + 1);
    readerRevisions.set(next);
  }

  async function sweep(): Promise<void> {
    const list = probes(app);
    const live = new Set(list.map(({ identity }) => identity));
    for (const identity of stamps.keys()) if (!live.has(identity)) stamps.delete(identity);
    const layout = app.workspace.layout.get();
    const revisions = readerRevisions.get();
    const open = [...revisions.keys()].filter((paneId) => layout && findPane(layout, paneId));
    if (open.length < revisions.size)
      readerRevisions.set(new Map(open.map((paneId) => [paneId, revisions.get(paneId)!])));
    for (const probe of list) {
      if (!app.hub.connected) return;
      await check(probe);
    }
  }

  return visiblePoll(app.hub.page, INTERVAL_MS, () => {
    if (checking || !app.hub.connected) return;
    checking = true;
    void sweep().finally(() => {
      checking = false;
    });
  });
}
