//! Accessible icon choice dialog for forms with a fixed icon palette.

import { For, Show } from "solid-js";
import { Button } from "./Fields";
import { Icon, type IconSlot } from "./Icon";
import { openDialog } from "./overlay";

/** A choice without a slot draws its label (e.g. "Automatic"). */
export interface IconChoice {
  readonly id: string;
  readonly label: string;
  readonly slot?: IconSlot;
}

function Glyph(props: { choice?: IconChoice }) {
  return (
    <Show when={props.choice?.slot} fallback={props.choice?.label ?? "Automatic"}>
      {(slot) => <Icon slot={slot()} />}
    </Show>
  );
}

export function IconPicker(props: {
  label: string;
  value: string;
  choices: readonly IconChoice[];
  onChange: (value: string) => void;
}) {
  const selected = () => props.choices.find(({ id }) => id === props.value);
  return (
    <Button
      onClick={() =>
        openDialog(props.label, (close) => (
          <div class="icon-picker-grid">
            <For each={props.choices}>
              {(choice) => (
                <button
                  type="button"
                  class="btn"
                  title={choice.label}
                  aria-label={choice.label}
                  aria-pressed={props.value === choice.id ? "true" : "false"}
                  onClick={() => {
                    props.onChange(choice.id);
                    close();
                  }}
                >
                  <Glyph choice={choice} />
                </button>
              )}
            </For>
          </div>
        ))
      }
    >
      <Show when={selected()?.slot}>
        {(slot) => (
          <>
            <Icon slot={slot()} />{" "}
          </>
        )}
      </Show>
      {selected()?.label ?? "Automatic"}
    </Button>
  );
}
