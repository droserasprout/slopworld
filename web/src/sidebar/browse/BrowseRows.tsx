//! Row chrome shared by Files, Git and Search:
//! checkout headings that fold, hover action buttons, and inline notes.
//! Keys reach rows through `keyboardRows`; hover buttons also show for the keyboard-focused row.

import type { JSX } from "@solidjs/web";
import { For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { Icon, type IconSlot } from "../../ui/kit/Icon";
import { useValue } from "../../ui/reactive";
import type { FoldState } from "./checkouts";
import "./browse.css";

export type RowAct = "view" | "edit" | "diff" | "stage" | "unstage" | "discard";
export type GroupAct = "diff" | "refresh";

/** Drawing order, left to right. */
const ROW_ORDER: readonly RowAct[] = ["view", "edit", "diff", "stage", "unstage", "discard"];
const ROW_ICONS: Record<RowAct, IconSlot> = {
  view: "eye",
  edit: "edit",
  diff: "diff",
  stage: "add",
  unstage: "remove",
  discard: "discard",
};
const ROW_TIPS: Record<RowAct, string> = {
  view: "View this file.",
  edit: "Open this file in an editor.",
  diff: "Show diff.",
  stage: "Stage changes.",
  unstage: "Unstage changes.",
  discard: "Discard working tree changes.",
};
const GROUP_ICONS: Record<GroupAct, IconSlot> = { diff: "diff", refresh: "refresh" };
const GROUP_TIPS: Record<GroupAct, string> = { diff: "Show diff.", refresh: "Refresh." };

/** Hover buttons; they replace the row tail while the row is hovered or keyboard-focused. */
export function RowActions(props: { acts: readonly RowAct[]; run: (act: RowAct) => void }) {
  const acts = () => ROW_ORDER.filter((act) => props.acts.includes(act));
  return (
    <span class="browse-actions">
      <For each={acts()}>
        {(act) => (
          <button
            type="button"
            class="browse-action"
            title={ROW_TIPS[act]}
            aria-label={ROW_TIPS[act]}
            onClick={(event) => {
              event.stopPropagation();
              props.run(act);
            }}
          >
            <Icon slot={ROW_ICONS[act]} class="browse-icon" />
          </button>
        )}
      </For>
    </span>
  );
}

export function GroupActions(props: { acts: readonly GroupAct[]; run: (act: GroupAct) => void }) {
  return (
    <span class="browse-actions">
      <For each={props.acts}>
        {(act) => (
          <button
            type="button"
            class="browse-action"
            title={GROUP_TIPS[act]}
            aria-label={GROUP_TIPS[act]}
            onClick={(event) => {
              event.stopPropagation();
              props.run(act);
            }}
          >
            <Icon slot={GROUP_ICONS[act]} class="browse-icon" />
          </button>
        )}
      </For>
    </span>
  );
}

/** A checkout or project heading: click folds, right-click opens its menu. */
export function HeadingRow(props: {
  label: string;
  depth: number;
  collapsed: boolean;
  tooltip: string;
  mainCheckout?: boolean;
  tail?: JSX.Element;
  actions?: JSX.Element;
  onToggle: () => void;
  onMenu?: (x: number, y: number) => void;
}) {
  return (
    <div
      class={["browse-heading", { nested: props.depth > 0 }]}
      role="treeitem"
      tabindex="-1"
      aria-level={props.depth + 1}
      aria-expanded={props.collapsed ? "false" : "true"}
      title={`${props.mainCheckout ? "Main checkout  " : ""}${props.tooltip}\n\nClick to ${props.collapsed ? "unfold" : "fold"}.`}
      onClick={() => props.onToggle()}
      onContextMenu={(event) => {
        if (!props.onMenu) return;
        event.preventDefault();
        props.onMenu(event.clientX, event.clientY);
      }}
    >
      <span class="browse-chevron" aria-hidden="true">
        <Icon slot={props.collapsed ? "chevron_right" : "chevron_down"} />
      </span>
      <span class="browse-label">{props.label}</span>
      <span class="browse-tail">{props.tail}</span>
      <Show when={props.actions}>
        <span class="browse-hover">{props.actions}</span>
      </Show>
    </div>
  );
}

export function NoteRow(props: { depth?: number; tone?: "faint" | "danger"; children: JSX.Element }) {
  return (
    <div
      class={["browse-note", props.tone ?? "faint"]}
      style={{ "padding-inline-start": `calc(var(--space-2) + ${(props.depth ?? 0) * 11}px)` }}
    >
      {props.children}
    </div>
  );
}

/** Right-aligned figures for a row or heading tail. */
export function Figure(props: { tone: "dim" | "faint" | "yes" | "warn" | "bad"; children: JSX.Element }) {
  return <span class={["browse-figure", props.tone]}>{props.children}</span>;
}

/** Whether a key is folded, following the fold state. */
export function useFolds(folds: FoldState): (key: string) => boolean {
  const toggled = useValue(folds.toggled);
  return (key) => toggled().has(key) !== folds.startsFolded;
}

/** Why the tree is empty, following every input the reason reads. */
export function useEmptyReason(): () => string {
  const {
    hub,
    services: { projects },
  } = useApp();
  const status = useValue(hub.status);
  const catalog = useValue(projects.catalog.value);
  const filter = useValue(projects.projectFilter);
  const selected = useValue(projects.selected);
  return () => (status(), catalog(), filter(), selected(), projects.emptyReason());
}
