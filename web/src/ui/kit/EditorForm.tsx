//! The tabbed editor dialog shared by the agent, template and project editors: the
//! tab rail, a body that locks while saving, Cancel and Save, and the save status.

import type { JSX } from "@solidjs/web";
import { type Accessor, For } from "solid-js";
import { Button, Status } from "./Fields";

/** The left tab rail is a tablist: Up/Down move between tabs. */
export function EditorForm<K extends string>(props: {
  /** Classes of the form and of its fieldset. */
  class: string;
  fieldsClass: string;
  tabs: readonly { key: K; label: string }[];
  active: Accessor<K>;
  onSelect: (key: K) => void;
  busy: boolean;
  error: string | null;
  /** Whether Save is enabled; by default, whenever nothing is being saved. */
  canSave?: boolean;
  /** Footer buttons before Cancel. */
  actions?: JSX.Element;
  onSubmit: (event: SubmitEvent) => void;
  close: () => void;
  children: JSX.Element;
}) {
  const move = (step: number) => {
    const at = props.tabs.findIndex((tab) => tab.key === props.active());
    const next = props.tabs[(at + step + props.tabs.length) % props.tabs.length];
    if (next) props.onSelect(next.key);
  };
  return (
    <form class={props.class} aria-busy={props.busy ? "true" : "false"} onSubmit={props.onSubmit}>
      <div class="tabbed-form">
        <div
          class="tabbed-rail"
          role="tablist"
          aria-orientation="vertical"
          onKeyDown={(e) => {
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              e.preventDefault();
              move(e.key === "ArrowDown" ? 1 : -1);
              const rail = e.currentTarget;
              queueMicrotask(() => rail.querySelector<HTMLElement>(".tabbed-tab.active")?.focus());
            }
          }}
        >
          <For each={props.tabs}>
            {(tab) => (
              <button
                type="button"
                role="tab"
                class={["tabbed-tab", { active: tab.key === props.active() }]}
                aria-selected={tab.key === props.active() ? "true" : "false"}
                tabindex={tab.key === props.active() ? 0 : -1}
                onClick={() => props.onSelect(tab.key)}
              >
                <span>{tab.label}</span>
              </button>
            )}
          </For>
        </div>
        <div class="tabbed-body" role="tabpanel">
          <fieldset class={props.fieldsClass} disabled={props.busy}>
            {props.children}
          </fieldset>
        </div>
        <footer class="tabbed-footer dialog-actions">
          {props.actions}
          <Button onClick={props.close} disabled={props.busy}>
            Cancel
          </Button>
          <Button type="submit" kind="primary" disabled={!(props.canSave ?? !props.busy)}>
            Save
          </Button>
        </footer>
      </div>
      <div role="status">
        <Status busy={props.busy} error={props.error} />
      </div>
    </form>
  );
}
