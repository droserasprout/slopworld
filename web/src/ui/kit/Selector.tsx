//! Form controls built on the menu: selectors, multi-selects, choice lists, tables and
//! the tabbed form layout.
//!
//! Selectors are labelled rows with nested options and multi-select; choice lists are
//! framed checkbox lists with groups, locked and warning rows; tables have fixed and
//! flexible columns.

import type { JSX } from "@solidjs/web";
import { type Accessor, createSignal, For, Show } from "solid-js";
import { Icon } from "./Icon";
import { closeOverlay, type MenuItem, type MenuTone, openMenuUnder } from "./overlay";

export interface SelectorOption<T> {
  readonly value?: T;
  readonly label: string;
  readonly disabled?: boolean;
  readonly tip?: string;
  readonly tone?: MenuTone;
  /** Opens a nested list instead of choosing a value. */
  readonly children?: () => readonly SelectorOption<T>[];
}

/**
 * A button showing the current choice that opens its options under itself. It opens
 * on mouse down, like a native select, so a press on an open selector closes it
 * instead of reopening. Enter, Space and Down open it from the keyboard.
 */
export function Selector<T>(props: {
  value: Accessor<T>;
  options: readonly SelectorOption<T>[] | (() => readonly SelectorOption<T>[]);
  onChange: (value: T) => void;
  /** Shown when no option matches the value, e.g. a custom or missing preset. */
  placeholder?: string;
  disabled?: boolean;
  tip?: string;
  label?: string;
}) {
  const [open, setOpen] = createSignal<number | null>(null);
  const options = () => (typeof props.options === "function" ? props.options() : props.options);
  const find = (list: readonly SelectorOption<T>[]): SelectorOption<T> | undefined => {
    for (const option of list) {
      if (option.children) {
        const found = find(option.children());
        if (found) return found;
      } else if (Object.is(option.value, props.value())) return option;
    }
    return undefined;
  };
  const current = () => find(options())?.label ?? props.placeholder ?? String(props.value() ?? "");
  const items = (list: readonly SelectorOption<T>[]): MenuItem[] =>
    list.map((option) => ({
      label: option.label,
      disabled: option.disabled,
      tip: option.tip,
      tone: option.tone,
      checked: option.children ? undefined : Object.is(option.value, props.value()),
      children: option.children ? () => items(option.children!()) : undefined,
      run: option.children ? undefined : () => props.onChange(option.value as T),
    }));
  // The open menu's id, read synchronously by the next press; the signal only styles.
  let menu: number | null = null;
  const toggle = (el: HTMLElement) => {
    if (menu !== null) {
      closeOverlay(menu);
      return;
    }
    menu = openMenuUnder(el, () => items(options()), {
      onClose: () => {
        menu = null;
        setOpen(null);
      },
    });
    setOpen(menu);
  };
  return (
    <button
      type="button"
      class={["input", "selector", { open: open() !== null }]}
      disabled={props.disabled}
      title={props.tip ?? find(options())?.tip ?? current()}
      data-tone={find(options())?.tone}
      aria-label={props.label}
      aria-haspopup="menu"
      aria-expanded={open() !== null ? "true" : "false"}
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.currentTarget.focus();
        toggle(e.currentTarget);
      }}
      onKeyDown={(e) => {
        if (e.key !== "Enter" && e.key !== " " && e.key !== "ArrowDown") return;
        e.preventDefault();
        toggle(e.currentTarget);
      }}
    >
      <span class="selector-value">{current()}</span>
      <span class="selector-arrow" aria-hidden="true">
        <Icon slot="chevron_down" />
      </span>
    </button>
  );
}

export interface MultiChoice {
  readonly label: string;
  selected(): boolean;
  toggle(): void;
}

/**
 * Several independent toggles behind one control (`UiSelector.MultiSelectRow`). The
 * summary lists the checked labels, or "None"; Space toggles without closing.
 */
export function MultiSelect(props: {
  choices: () => readonly MultiChoice[];
  summary?: () => string | undefined;
  disabled?: boolean;
  label?: string;
}) {
  const [open, setOpen] = createSignal<number | null>(null);
  const [version, setVersion] = createSignal(0);
  const summary = () => {
    version();
    return (
      props.summary?.() ??
      (props
        .choices()
        .filter((choice) => choice.selected())
        .map((choice) => choice.label)
        .join(", ") ||
        "None")
    );
  };
  const items = (): MenuItem[] =>
    props.choices().map((choice) => ({
      label: choice.label,
      checked: () => choice.selected(),
      run: () => {
        choice.toggle();
        setVersion((n) => n + 1);
      },
    }));
  let menu: number | null = null;
  const toggle = (el: HTMLElement) => {
    if (menu !== null) {
      closeOverlay(menu);
      return;
    }
    menu = openMenuUnder(el, items, {
      onClose: () => {
        menu = null;
        setOpen(null);
      },
    });
    setOpen(menu);
  };
  return (
    <button
      type="button"
      class={["input", "selector", { open: open() !== null }]}
      disabled={props.disabled}
      title={summary()}
      aria-label={props.label}
      aria-haspopup="menu"
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.currentTarget.focus();
        toggle(e.currentTarget);
      }}
      onKeyDown={(e) => {
        if (e.key !== "Enter" && e.key !== " " && e.key !== "ArrowDown") return;
        e.preventDefault();
        toggle(e.currentTarget);
      }}
    >
      <span class="selector-value">{summary()}</span>
      <span class="selector-arrow" aria-hidden="true">
        <Icon slot="chevron_down" />
      </span>
    </button>
  );
}

/** A labelled form row with the control right-aligned (`UiSelector.DrawRow`). */
export function FormRow(props: {
  class?: string;
  label: string;
  hint?: string;
  disabled?: boolean;
  /** Shown after the label text, e.g. a help button. */
  labelExtra?: JSX.Element;
  children: JSX.Element;
}) {
  return (
    <div class={["form-row", props.class, { disabled: props.disabled }]}>
      <span class="form-row-label" title={props.hint}>
        {props.label}
        {props.labelExtra}
      </span>
      <div class="form-row-control">{props.children}</div>
    </div>
  );
}

export interface Choice {
  readonly key: string;
  readonly label: string;
  readonly group?: string;
  readonly tip?: string;
  readonly on: boolean;
  /** Checked and fixed, e.g. a preset inherited from the command. */
  readonly locked?: boolean;
  /** Draw the row in the warning color, e.g. host access. */
  readonly warn?: boolean;
}

/**
 * A framed, scrolling checkbox list with optional group headings (`UiChoiceList`).
 * Adapters compute implicit and locked state; the list only reports changes.
 */
export function ChoiceList(props: {
  choices: readonly Choice[];
  empty: string;
  onChange: (key: string, on: boolean) => void;
  maxHeight?: string;
}) {
  const grouped = () => {
    const rows: ({ heading: string } | Choice)[] = [];
    let group: string | undefined;
    for (const choice of props.choices) {
      if (choice.group && choice.group !== group) rows.push({ heading: choice.group });
      group = choice.group;
      rows.push(choice);
    }
    return rows;
  };
  return (
    <div class="choice-list" style={{ "max-height": props.maxHeight ?? "16rem" }}>
      <Show when={props.choices.length > 0} fallback={<div class="choice-empty">{props.empty}</div>}>
        {/* Rows are rebuilt on every change; keying them keeps their DOM. */}
        <For each={grouped()} keyed={(row) => ("heading" in row ? `heading:${row.heading}` : `choice:${row.key}`)}>
          {(row) => (
            <Show
              when={"heading" in row() ? (row() as { heading: string }) : null}
              fallback={<ChoiceRow choice={row() as Choice} onChange={props.onChange} />}
            >
              {(heading) => <div class="choice-heading">{heading().heading}</div>}
            </Show>
          )}
        </For>
      </Show>
    </div>
  );
}

function ChoiceRow(props: { choice: Choice; onChange: (key: string, on: boolean) => void }) {
  return (
    <label class={["choice-row", { locked: props.choice.locked, warn: props.choice.warn }]} title={props.choice.tip}>
      <input
        type="checkbox"
        checked={props.choice.on || props.choice.locked}
        disabled={props.choice.locked}
        onChange={(e) => props.onChange(props.choice.key, e.currentTarget.checked)}
      />
      <span>{props.choice.label}</span>
    </label>
  );
}

export interface Column<T> {
  readonly label: string;
  /** A fixed width in px; omit for a flexible column that takes the remaining space. */
  readonly width?: number;
  readonly align?: "start" | "center" | "end";
  cell(row: T): JSX.Element;
}

/**
 * A compact settings table (`UiTable`): fixed columns keep their width, flexible ones
 * share the rest, and when the table is narrow fixed columns shrink together.
 */
export function Table<T>(props: {
  columns: readonly Column<T>[];
  rows: readonly T[];
  empty?: string;
  key?: (row: T) => string;
}) {
  const template = () =>
    props.columns.map((column) => (column.width ? `minmax(0, ${column.width}px)` : "minmax(0, 1fr)")).join(" ");
  return (
    <div class="kit-table" role="table" style={{ "grid-template-columns": template() }}>
      <div class="kit-table-row head" role="row">
        <For each={props.columns}>
          {(column) => (
            <div class={["kit-table-cell", column.align ?? "start"]} role="columnheader">
              {column.label}
            </div>
          )}
        </For>
      </div>
      <Show
        when={props.rows.length > 0}
        fallback={<div class="kit-table-empty">{props.empty ?? "Nothing to show."}</div>}
      >
        <For each={props.rows}>
          {(row) => (
            <div class="kit-table-row" role="row">
              <For each={props.columns}>
                {(column) => (
                  <div class={["kit-table-cell", column.align ?? "start"]} role="cell">
                    {column.cell(row)}
                  </div>
                )}
              </For>
            </div>
          )}
        </For>
      </Show>
    </div>
  );
}

/**
 * A dialog or page with a left tab rail, a body and a footer (`TabbedFormLayout`).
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
