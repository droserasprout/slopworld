//! Framed checkbox lists with groups, locked and warning rows.

import { For, Show } from "solid-js";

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
 * A framed, scrolling checkbox list with optional group headings.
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
