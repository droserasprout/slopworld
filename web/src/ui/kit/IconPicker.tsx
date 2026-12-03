//! Accessible icon choice dialog for forms with a fixed icon palette.

import { For } from "solid-js";
import { Button } from "./Fields";
import { openDialog } from "./overlay";

export interface IconChoice {
  readonly id: string;
  readonly label: string;
  readonly glyph: string;
}

export function IconPicker(props: {
  label: string;
  value: string;
  choices: readonly IconChoice[];
  onChange: (value: string) => void;
}) {
  const selected = () => props.choices.find(({ id }) => id === props.value);
  return <Button onClick={() => openDialog(props.label, (close) =>
    <div class="icon-picker-grid">
      <For each={props.choices}>{(choice) => <button type="button" class="btn" title={choice.label}
        aria-label={choice.label} aria-pressed={props.value === choice.id ? "true" : "false"}
        onClick={() => { props.onChange(choice.id); close(); }}>{choice.glyph}</button>}</For>
    </div>,
  )}>{selected()?.glyph ?? "×"} {selected()?.label ?? "Automatic"}</Button>;
}
