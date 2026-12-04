//! Row chrome shared by Files, Git and Search (mod `ContentTreeView`, `RowActions`):
//! checkout headings that fold, hover action buttons, and inline notes.

import { For, Show } from "solid-js";
import type { JSX } from "@solidjs/web";
import add from "../../ui/icons/add.png";
import diff from "../../ui/icons/diff.png";
import discard from "../../ui/icons/discard.png";
import edit from "../../ui/icons/edit.png";
import eye from "../../ui/icons/eye.png";
import refresh from "../../ui/icons/refresh.png";
import remove from "../../ui/icons/remove.png";
import { useApp } from "../../app/context";
import { useValue } from "../../ui/reactive";
import "./browse.css";

export type RowAct = "view" | "edit" | "diff" | "stage" | "unstage" | "discard";
export type GroupAct = "diff" | "refresh";

/** Drawing order, left to right (mod `RowActions.Order`). */
const ROW_ORDER: readonly RowAct[] = ["view", "edit", "diff", "stage", "unstage", "discard"];
const ROW_ICONS: Record<RowAct, string> = { view: eye, edit, diff, stage: add, unstage: remove, discard };
const ROW_TIPS: Record<RowAct, string> = {
  view: "View this file.",
  edit: "Open this file in an editor.",
  diff: "Show diff.",
  stage: "Stage changes.",
  unstage: "Unstage changes.",
  discard: "Discard working tree changes.",
};
const GROUP_ICONS: Record<GroupAct, string> = { diff, refresh };
const GROUP_TIPS: Record<GroupAct, string> = { diff: "Show diff.", refresh: "Refresh." };

function Icon(props: { src: string }) {
  return <span class="browse-icon" aria-hidden="true" style={{ "mask-image": `url(${props.src})`, "-webkit-mask-image": `url(${props.src})` }} />;
}

/** Hover buttons; they replace the row tail while the row is hovered. */
export function RowActions(props: { acts: readonly RowAct[]; run: (act: RowAct) => void }) {
  const acts = () => ROW_ORDER.filter((act) => props.acts.includes(act));
  return (
    <span class="browse-actions">
      <For each={acts()}>{(act) => (
        <button type="button" class="browse-action" title={ROW_TIPS[act]} aria-label={ROW_TIPS[act]}
          onClick={(event) => { event.stopPropagation(); props.run(act); }}>
          <Icon src={ROW_ICONS[act]} />
        </button>
      )}</For>
    </span>
  );
}

export function GroupActions(props: { acts: readonly GroupAct[]; run: (act: GroupAct) => void }) {
  return (
    <span class="browse-actions">
      <For each={props.acts}>{(act) => (
        <button type="button" class="browse-action" title={GROUP_TIPS[act]} aria-label={GROUP_TIPS[act]}
          onClick={(event) => { event.stopPropagation(); props.run(act); }}>
          <Icon src={GROUP_ICONS[act]} />
        </button>
      )}</For>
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
    <div class={["browse-heading", { nested: props.depth > 0 }]} role="treeitem" aria-expanded={props.collapsed ? "false" : "true"}
      title={`${props.mainCheckout ? "Main checkout  " : ""}${props.tooltip}\n\nClick to ${props.collapsed ? "unfold" : "fold"}.`}
      onClick={() => props.onToggle()}
      onContextMenu={(event) => {
        if (!props.onMenu) return;
        event.preventDefault();
        props.onMenu(event.clientX, event.clientY);
      }}>
      <span class="browse-chevron" aria-hidden="true">{props.collapsed ? "▸" : "▾"}</span>
      <span class="browse-label">{props.label}</span>
      <span class="browse-tail">{props.tail}</span>
      <Show when={props.actions}><span class="browse-hover">{props.actions}</span></Show>
    </div>
  );
}

export function NoteRow(props: { depth?: number; tone?: "faint" | "danger"; children: JSX.Element }) {
  return (
    <div class={["browse-note", props.tone ?? "faint"]} style={{ "padding-inline-start": `calc(var(--space-2) + ${(props.depth ?? 0) * 11}px)` }}>
      {props.children}
    </div>
  );
}

/** Right-aligned figures for a row or heading tail (mod `GitView.Tail`). */
export function Figure(props: { tone: "dim" | "faint" | "yes" | "warn" | "bad"; children: JSX.Element }) {
  return <span class={["browse-figure", props.tone]}>{props.children}</span>;
}

/** Why the tree is empty, following every input the reason reads. */
export function useEmptyReason(): () => string {
  const { hub, services: { projects } } = useApp();
  const status = useValue(hub.status);
  const catalog = useValue(projects.catalog.value);
  const filter = useValue(projects.projectFilter);
  const selected = useValue(projects.selected);
  return () => (status(), catalog(), filter(), selected(), projects.emptyReason());
}
