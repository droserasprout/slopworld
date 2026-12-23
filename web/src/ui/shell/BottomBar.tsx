//! A narrow screen's navigation: the screens used most, the agent list, and the rest under
//! More. Buttons keep focus where it is, so an open soft keyboard stays as it was.

import { For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { openJukeboxMenu } from "../../views/jukebox/jukeboxMenu";
import { openSettings } from "../../views/settings/SettingsView";
import { Icon, type IconSlot } from "../kit/Icon";
import { type MenuItem, openMenu } from "../kit/overlay";
import { useValue } from "../reactive";
import type { useScreenNav } from "./screenNav";

type Slot = "queue" | "agents" | "board" | "flows" | "more";
const SLOTS: readonly { id: Slot; title: string; icon: IconSlot }[] = [
  { id: "queue", title: "Queue", icon: "inbox" },
  { id: "agents", title: "Agents", icon: "agents" },
  { id: "board", title: "Board", icon: "board" },
  { id: "flows", title: "Flows", icon: "flows" },
  { id: "more", title: "More", icon: "ellipsis" },
];

export function BottomBar(props: { nav: ReturnType<typeof useScreenNav> }) {
  const app = useApp();
  const agentsOpen = useValue(app.workspace.agentsOpen);
  const current = (): Slot => {
    if (agentsOpen()) return "agents";
    const screen = props.nav.current();
    if (screen === "code" || screen === "library") return "more";
    return screen ?? "agents";
  };
  const badge = (id: Slot) =>
    id === "more" ? props.nav.badge("code") : id === "agents" ? undefined : props.nav.badge(id);

  const show = (command: string, on: boolean) => {
    app.workspace.agentsOpen.set(false);
    // A tap on the shown screen keeps it: going back is the top bar's button.
    if (!on) app.commands.run(command);
  };
  const more = (): MenuItem[] => {
    const screen = props.nav.current();
    const visible = (id: string) => !agentsOpen() && screen === id;
    return [
      { label: "Code", run: () => show("sidebar.files", visible("code")) },
      { label: "Library", run: () => show("sidebar.library", visible("library")) },
      { label: "Tasks", run: () => app.workspace.open("tasks", {}, { reuseBy: [] }) },
      { label: "", separator: true },
      { label: "Commands", run: () => app.workspace.paletteOpen.set(true) },
      { label: "Usage", run: () => openSettings(app, "usage") },
      { label: "Jukebox", run: () => openJukeboxMenu(app, undefined, { x: innerWidth, y: innerHeight }) },
      { label: "Settings", run: () => openSettings(app) },
    ].map((item) =>
      "run" in item ? { ...item, run: () => (app.workspace.agentsOpen.set(false), item.run?.()) } : item,
    );
  };
  const press = (id: Slot, event: MouseEvent & { currentTarget: HTMLElement }) => {
    const on = !agentsOpen() && current() === id;
    if (id === "agents") app.workspace.agentsOpen.set(!agentsOpen());
    else if (id === "more") {
      const box = event.currentTarget.getBoundingClientRect();
      openMenu(box.right, box.top - 4, more());
    } else show(id === "queue" ? "inbox.toggle" : `${id}.toggle`, on);
  };

  return (
    <nav class="bottom-bar" aria-label="Screens">
      <For each={SLOTS}>
        {(slot) => (
          <button
            type="button"
            class={["bottom-link", { active: current() === slot.id }]}
            aria-label={[slot.title, badge(slot.id)?.tip].filter(Boolean).join(": ")}
            aria-current={current() === slot.id ? "page" : undefined}
            aria-haspopup={slot.id === "more" ? "menu" : undefined}
            onMouseDown={(event) => event.preventDefault()}
            onClick={(event) => press(slot.id, event)}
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
            {slot.title}
          </button>
        )}
      </For>
    </nav>
  );
}
