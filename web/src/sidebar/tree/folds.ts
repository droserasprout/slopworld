//! Sidebar view state kept in the device preference layer: folded node ids and the
//! tree pane's share of the sidebar column. Node ids come from `nodes.ts`, so folds
//! survive regrouping and a future custom layout.

import type { PreferencesService } from "../../app/services/preferences";

const FOLDS = "sidebarFolds";
const TREE_FRACTION = "sidebarTreeFraction";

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

/** Share of the sidebar column given to the tree while a tab pane is open below it. */
export function treeFraction(device: Readonly<Record<string, unknown>>): number {
  const saved = device[TREE_FRACTION];
  return typeof saved === "number" && Number.isFinite(saved) ? clampFraction(saved) : 0.55;
}

export function setTreeFraction(preferences: PreferencesService, fraction: number): void {
  preferences.set("device", TREE_FRACTION, Math.round(clampFraction(fraction) * 1000) / 1000);
}

export function clampFraction(fraction: number): number {
  return Math.min(0.9, Math.max(0.1, fraction));
}
