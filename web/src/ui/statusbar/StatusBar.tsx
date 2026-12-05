//! The bottom status bar: the daemon item (mark, host, connection) and the reload
//! offer for a newer client build on the left, the jukebox on the right. Provider usage
//! and the Board button live in the top bar; items stay separate components so they
//! can move between the bars.

import { Show } from "solid-js";
import { clientUpdate } from "../../app/bundleUpdates";
import { useApp } from "../../app/context";
import { useValue } from "../reactive";
import { DaemonStatus } from "./DaemonStatus";
import { JukeboxStatus } from "./JukeboxStatus";
import "./statusbar.css";

export function StatusBar() {
  const app = useApp();
  const layers = useValue(app.services.preferences.layers);
  const update = useValue(clientUpdate);
  return (
    <footer class="statusbar" aria-label="Workspace status">
      <DaemonStatus />
      <Show when={update()}>
        <button
          type="button"
          class="statusbar-update"
          title="A newer build of the web client is available"
          onClick={() => location.reload()}
        >
          Update available · Reload
        </button>
      </Show>
      <span class="statusbar-fill" />
      <Show when={layers().device.statusbarJukebox !== false}>
        <JukeboxStatus />
      </Show>
    </footer>
  );
}
