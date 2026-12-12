//! Keyboard: capture shortcuts for registered workspace commands.

import { createSignal, For, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../../app/context";
import { object } from "../../../app/services/preferences";
import { Button } from "../../../ui/kit/Fields";
import { normalizeChord, shortcutLabel } from "../../../workspace/commands";
import { controls, Group, SettingRow } from "../controls";
import { captureKey } from "../keyCapture";

export function Keybindings() {
  const { commands } = useApp();
  const c = controls();
  const [list, setList] = createSignal(commands.list());
  const [active, setActive] = createSignal("");
  onSettled(() => commands.subscribe(() => setList(commands.list())));
  const keys = (id: string) => {
    list();
    return commands.keysFor(id);
  };
  const conflicts = (id: string) =>
    list().filter((other) => other.id !== id && keys(id).some((key) => keys(other.id).includes(key)));
  const change = (id: string, key: string) => {
    const overrides = { ...object(c.read("shared", "keybindings")) };
    overrides[id] = key ? [key] : [];
    c.set("shared", "keybindings", overrides);
  };
  return (
    <Group title="Commands" scope="shared">
      <div class="settings-actions">
        <Button
          onClick={() => {
            c.reset("shared", "keybindings");
            setActive("");
          }}
        >
          Restore defaults
        </Button>
        <span>Press Ctrl+Shift+Backspace while rebinding to clear a shortcut.</span>
      </div>
      {/* Each row is a command, found by its own name in the palette, not by settings search. */}
      <div class="settings-search-skip" data-search-skip>
        <For each={list()} keyed={(command) => command.id}>
          {(command) => {
            // Rows are keyed by id, so the id never changes for a row.
            const id = untrack(() => command().id);
            const customized = () =>
              Object.hasOwn(object(c.read("shared", "keybindings")), id) &&
              JSON.stringify(keys(id)) !== JSON.stringify((command().keys ?? []).map(normalizeChord));
            return (
              <SettingRow
                label={command().title}
                reset={customized() ? () => c.removeEntry("shared", "keybindings", id) : undefined}
              >
                <button
                  class="btn"
                  type="button"
                  data-keybinding
                  aria-label={`Rebind ${command().title}`}
                  onClick={() => setActive(id)}
                  onBlur={() => setActive("")}
                  onKeyDown={(event) => {
                    if (active() !== id) return;
                    event.preventDefault();
                    event.stopPropagation();
                    const key = captureKey(event);
                    if (key === undefined) return;
                    setActive("");
                    if (key !== null) change(id, key);
                  }}
                >
                  {active() === id ? "Press a key…" : keys(id).map(shortcutLabel).join(", ") || "Unbound"}
                </button>
                <Show when={conflicts(id).length}>
                  <small class="field-error">
                    Also assigned to{" "}
                    {conflicts(id)
                      .map(({ title }) => title)
                      .join(", ")}
                    .
                  </small>
                </Show>
              </SettingRow>
            );
          }}
        </For>
      </div>
    </Group>
  );
}
