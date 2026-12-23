//! Sidebar view state kept in the device preference layer: folded node ids. They
//! come from `nodes.ts`, so folds survive regrouping and a future custom layout.

import type { PreferencesService } from "../../app/services/preferences";

const FOLDS = "sidebarFolds";

export function foldedIds(device: Readonly<Record<string, unknown>>): ReadonlySet<string> {
  const saved = device[FOLDS];
  return new Set(Array.isArray(saved) ? saved.filter((id): id is string => typeof id === "string") : []);
}

export function setFolded(preferences: PreferencesService, ids: readonly string[], folded: boolean): void {
  const next = new Set(foldedIds(preferences.layers.get().device));
  for (const id of ids) {
    if (folded) next.add(id);
    else next.delete(id);
  }
  preferences.set("device", FOLDS, [...next].sort());
}
