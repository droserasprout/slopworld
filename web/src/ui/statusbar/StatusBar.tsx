//! The bottom status bar: Board and Jukebox shortcuts. Provider usage lives in the
//! top bar (`topbar/UsageWidget`); items stay separate components so they can move
//! between the bars.

import { Show } from "solid-js";
import { useApp } from "../../app/context";
import { useValue } from "../reactive";
import { JukeboxStatus } from "./JukeboxStatus";
import "./statusbar.css";

export function StatusBar() {
  const app = useApp();
  const layers = useValue(app.services.preferences.layers);
  return (
    <footer class="statusbar" aria-label="Workspace status">
      <span class="statusbar-fill" />
      <Show when={layers().device.statusbarBoard !== false}>
        <button class="topbar-button" type="button" onClick={() => app.commands.run("board.toggle")}>Board</button>
      </Show>
      <Show when={layers().device.statusbarJukebox !== false}><JukeboxStatus /></Show>
    </footer>
  );
}
