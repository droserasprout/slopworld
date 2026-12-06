//! Application shell: a full-height sidebar beside the workspace column (top bar,
//! panes), the status bar beneath both, and global key routing.

import { onSettled, Show } from "solid-js";
import { useApp } from "../app/context";
import { openJukeboxMenu } from "../views/jukebox/jukeboxMenu";
import { toggleSettings } from "../views/settings/SettingsView";
import { CommandPalette } from "./CommandPalette";
import { routeGlobalKey } from "./keyRouting";
import { Bubble } from "./kit/bubble";
import { Overlays } from "./kit/Dialogs";
import { Icon } from "./kit/Icon";
import { Notices, showNotice } from "./kit/notice";
import { useValue } from "./reactive";
import { Sidebar, SidebarBookmark } from "./Sidebar";
import { StatusBar } from "./statusbar/StatusBar";
import { TopBarContext } from "./TopBarContext";
import { UsageWidget } from "./topbar/UsageWidget";
import { WorkspaceView } from "./WorkspaceView";

export function App() {
  const app = useApp();
  const status = useValue(app.hub.status);
  const layers = useValue(app.services.preferences.layers);
  const boardKeys = () => {
    const keys = app.commands.keysFor("board.toggle");
    return keys.length ? ` (${keys[0]})` : "";
  };
  const sidebarVisible = useValue(app.workspace.sidebarVisible);

  // A terminal program's clipboard write that no recent input explains waits for a click.
  onSettled(() =>
    app.hub.clipboardRequest.subscribe((request) => {
      if (!request) return;
      const size = request.text.length === 1 ? "1 character" : `${request.text.length} characters`;
      showNotice(`${request.name} wants to copy ${size} to the clipboard`, "info", {
        label: "Copy",
        run: request.accept,
      });
    }),
  );

  // Global chords run in the capture phase so they win over focused inputs and
  // terminals. Everything unbound reaches the focused element untouched.
  onSettled(() => {
    const onKey = (e: KeyboardEvent) => {
      const command = routeGlobalKey(app, e);
      if (!command) return;
      e.preventDefault();
      e.stopPropagation();
      command.run();
    };
    window.addEventListener("keydown", onKey, { capture: true });
    return () => window.removeEventListener("keydown", onKey, { capture: true });
  });

  return (
    <div class="app">
      <div class="body">
        <Show when={sidebarVisible()} fallback={<SidebarBookmark open={false} />}>
          <Sidebar />
        </Show>
        {/* The sidebar runs full height; the top bar heads the workspace column only. */}
        <div class="workspace-column">
          <header class="topbar">
            <TopBarContext />
            <UsageWidget />
            <button
              type="button"
              class="topbar-button"
              onClick={() => app.workspace.paletteOpen.set(true)}
              title="Command palette (Ctrl+`)"
              aria-label="Command palette"
            >
              <Icon slot="command" />
            </button>
            <Show when={layers().device.statusbarBoard !== false}>
              <button
                type="button"
                class="topbar-button"
                aria-label="Board"
                title={`Board${boardKeys()}`}
                onClick={() => app.commands.run("board.toggle")}
              >
                <Icon slot="board" />
              </button>
            </Show>
            <button
              type="button"
              class="topbar-button"
              aria-label="Jukebox"
              title="Jukebox"
              aria-haspopup="menu"
              onClick={(event) => openJukeboxMenu(app, event.currentTarget)}
            >
              <Icon slot="music" />
            </button>
            <button
              type="button"
              class="topbar-button"
              aria-label="Settings"
              title="Settings"
              onClick={() => toggleSettings(app)}
            >
              <Icon slot="gear" />
            </button>
          </header>
          <main class={["main", { offline: status().kind !== "connected" }]}>
            <WorkspaceView />
          </main>
        </div>
      </div>
      <StatusBar />
      <CommandPalette />
      <Notices />
      <Bubble />
      <Overlays />
    </div>
  );
}
