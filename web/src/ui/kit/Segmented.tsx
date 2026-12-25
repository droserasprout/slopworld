//! One choice of a few, all of them visible: a click picks one, without opening a menu.

import { For } from "solid-js";

export interface Segment {
  readonly value: string;
  readonly label: string;
  readonly tip?: string;
}

let groups = 0;

/**
 * A labelled row of segments. Native radio buttons underneath give it arrow keys and a
 * single Tab stop. A value no segment has leaves all of them unchecked.
 */
export function Segmented(props: {
  label: string;
  /** Shown over the label. */
  tip?: string;
  value: () => string;
  options: readonly Segment[];
  onChange: (value: string) => void;
}) {
  const name = `segmented-${++groups}`;
  return (
    <div class="segmented-row" role="radiogroup" aria-label={props.label}>
      <span class="segmented-label" title={props.tip}>
        {props.label}
      </span>
      <div class="segmented">
        <For each={props.options}>
          {(option) => (
            <label class="segment" title={option.tip}>
              <input
                type="radio"
                name={name}
                value={option.value}
                checked={props.value() === option.value}
                onChange={() => props.onChange(option.value)}
              />
              <span>{option.label}</span>
            </label>
          )}
        </For>
      </div>
    </div>
  );
}
