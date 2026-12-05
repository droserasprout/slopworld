//! View registry: everything that can occupy a workspace pane.
//!
//! A view is identified by a stable ID (persisted in layouts) and receives its pane's
//! string props. Views own their content and state; the workspace owns placement.
//! Register new views in `views/index.ts`.

import type { Accessor } from "solid-js";
import type { JSX } from "@solidjs/web";
import type { PaneRef } from "../workspace/layout";
import type { IconSlot } from "../ui/kit/Icon";

export interface ViewProps {
  readonly pane: PaneRef;
  /** The pane is its group's visible tab. */
  readonly visible: Accessor<boolean>;
  /** The pane is the workspace's focused pane. */
  readonly focused: Accessor<boolean>;
}

export interface ViewDefinition {
  readonly id: string;
  /** Tab title from the pane's props. */
  title(props: Readonly<Record<string, string>>): string;
  /** Optional longer tooltip. */
  tooltip?(props: Readonly<Record<string, string>>): string;
  /** Icon on the view's rows in the workspace tree. */
  readonly icon?: IconSlot;
  component(props: ViewProps): JSX.Element;
}

const views = new Map<string, ViewDefinition>();

export function registerViews(definitions: readonly ViewDefinition[]): void {
  for (const definition of definitions) views.set(definition.id, definition);
}

export function viewDefinition(id: string): ViewDefinition | undefined {
  return views.get(id);
}

export function isKnownView(id: string): boolean {
  return views.has(id);
}
