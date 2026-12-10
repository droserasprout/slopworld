//! Settings tables with fixed and flexible columns.

import type { JSX } from "@solidjs/web";
import { For, Show } from "solid-js";

export interface Column<T> {
  readonly label: string;
  /** A fixed width in px; omit for a flexible column that takes the remaining space. */
  readonly width?: number;
  readonly align?: "start" | "center" | "end";
  cell(row: T): JSX.Element;
}

/**
 * A compact settings table: fixed columns keep their width, flexible ones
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
