//! The tabbed layout of editors and settings pages.

import type { JSX } from "@solidjs/web";
import { type Accessor, For, Show } from "solid-js";

/**
 * A dialog or page with a left tab rail, a body and a footer.
 * The rail is a tablist: Up/Down move between tabs.
 */
export function TabbedForm<K extends string>(props: {
  tabs: readonly { key: K; label: string; badge?: string }[];
  active: Accessor<K>;
  onSelect: (key: K) => void;
  children: JSX.Element;
  footer?: JSX.Element;
}) {
  const move = (step: number) => {
    const at = props.tabs.findIndex((tab) => tab.key === props.active());
    const next = props.tabs[(at + step + props.tabs.length) % props.tabs.length];
    if (next) props.onSelect(next.key);
  };
  return (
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
              <Show when={tab.badge}>
                <span class="tabbed-badge">{tab.badge}</span>
              </Show>
            </button>
          )}
        </For>
      </div>
      <div class="tabbed-body" role="tabpanel">
        {props.children}
      </div>
      <Show when={props.footer}>
        <footer class="tabbed-footer dialog-actions">{props.footer}</footer>
      </Show>
    </div>
  );
}
