//! Sidebar tab registry. Tab IDs are persisted; unknown IDs fall back to the first tab.
//!
//! Tabs fill the lower sidebar pane below the always-on tree: Files, Git, Search,
//! Tasks and Library with the mod's F2–F6 defaults. Register tabs in `sidebar/index.ts`.

import type { JSX } from "@solidjs/web";
import type { AppContext } from "../app/context";
import type { IconSlot } from "../ui/kit/Icon";

export interface SidebarTab {
  readonly id: string;
  readonly title: string;
  readonly icon: IconSlot;
  /** Default chord for show/hide. */
  readonly key?: string;
  readonly order: number;
  component(): JSX.Element;
  /** Icon buttons at the right of the tab's header (mod `SidebarTabDefinition.DrawActions`). */
  actions?(): JSX.Element;
  /** View: Refresh Sidebar while this tab is shown (mod `Sidebar.RefreshCurrentView`). */
  refresh?(app: AppContext): void;
  /** View: Fold All / Unfold All while this tab is shown (mod `Sidebar.SetAllFolds`). */
  readonly folds?: { allFolded(): boolean; setAll(folded: boolean): void };
}

const tabs = new Map<string, SidebarTab>();

export function registerSidebarTabs(definitions: readonly SidebarTab[]): void {
  for (const tab of definitions) tabs.set(tab.id, tab);
}

export function sidebarTabs(): SidebarTab[] {
  return [...tabs.values()].sort((a, b) => a.order - b.order);
}

export function sidebarTab(id: string): SidebarTab {
  return tabs.get(id) ?? sidebarTabs()[0]!;
}
