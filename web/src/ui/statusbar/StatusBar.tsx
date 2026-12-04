//! The bottom status bar: the daemon item (mark, host, connection) on the left, the
//! jukebox on the right. Provider usage and the Board button live in the top bar;
//! items stay separate components so they can move between the bars.

import { Show } from "solid-js";
import { useApp } from "../../app/context";
import { useValue } from "../reactive";
import { JukeboxStatus } from "./JukeboxStatus";
import { DaemonStatus } from "./DaemonStatus";
import "./statusbar.css";

export function StatusBar() {
  const app = useApp();
  const layers = useValue(app.services.preferences.layers);
  return (
    <footer class="statusbar" aria-label="Workspace status">
      <DaemonStatus />
      <span class="statusbar-fill" />
      <Show when={layers().device.statusbarJukebox !== false}><JukeboxStatus /></Show>
    </footer>
  );
}
