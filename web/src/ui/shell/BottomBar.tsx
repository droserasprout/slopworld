//! A narrow screen's navigation: the screens used most, the agent list, and in the middle the
//! palette, which finds the rest. Buttons keep focus where it is, so an open soft keyboard stays as it was.

import { For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { Icon, type IconSlot } from "../kit/Icon";
import { useValue } from "../reactive";
import type { useScreenNav } from "./screenNav";

type Slot = "queue" | "agents" | "board" | "flows" | "palette";
const SLOTS: readonly { id: Slot; title: string; icon: IconSlot }[] = [
  { id: "queue", title: "Queue", icon: "inbox" },
  { id: "agents", title: "Agents", icon: "agents" },
  { id: "palette", title: "Command palette", icon: "command" },
  { id: "board", title: "Board", icon: "board" },
  { id: "flows", title: "Flows", icon: "flows" },
];

export function BottomBar(props: { nav: ReturnType<typeof useScreenNav> }) {
  const app = useApp();
  const agentsOpen = useValue(app.workspace.agentsOpen);
  const current = (): Slot | undefined => {
    if (agentsOpen()) return "agents";
    const screen = props.nav.current();
    if (screen === "code" || screen === "library") return undefined;
    return screen ?? "agents";
  };
  // Code is reached through the palette, so its unsaved files show there.
  const badge = (id: Slot) =>
    id === "palette" ? props.nav.badge("code") : id === "agents" ? undefined : props.nav.badge(id);

  const show = (command: string, on: boolean) => {
    app.workspace.agentsOpen.set(false);
    // A tap on the shown screen keeps it, also from under the agent list: going back is the
    // top bar's button.
    if (!on) app.commands.run(command);
  };
  const press = (id: Slot) => {
    if (id === "agents") app.workspace.agentsOpen.set(!agentsOpen());
    else if (id === "palette") {
      app.workspace.agentsOpen.set(false);
      app.workspace.paletteOpen.set(true);
    } else show(id === "queue" ? "inbox.toggle" : `${id}.toggle`, props.nav.current() === id);
  };

  return (
    <nav class="bottom-bar" aria-label="Screens">
      <For each={SLOTS}>
        {(slot) => (
          <button
            type="button"
            class={["bottom-link", { active: current() === slot.id, "bottom-box": slot.id === "palette" }]}
            aria-label={[slot.title, badge(slot.id)?.tip].filter(Boolean).join(": ")}
            aria-current={current() === slot.id ? "page" : undefined}
            aria-haspopup={slot.id === "palette" ? "dialog" : undefined}
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => press(slot.id)}
          >
            <span class="bottom-icon">
              <Icon slot={slot.icon} />
              <Show when={badge(slot.id)}>
                {(shown) => (
                  <span class={["screen-badge", { dot: !shown().text }]} title={shown().tip}>
                    {shown().text}
                  </span>
                )}
              </Show>
            </span>
            {slot.id === "palette" ? undefined : slot.title}
          </button>
        )}
      </For>
    </nav>
  );
}
