//! Application shell: a full-height sidebar beside the workspace column (top bar,
//! panes), the status bar beneath both, and global key routing.
//! Narrow screens float the sidebar under the top bar, toggled from the bar's left end,
//! and fold the bar's tools into a floating second row behind its right-end button.

import { createSignal, onSettled, Show } from "solid-js";
import { useApp } from "../app/context";
import { describeError } from "../protocol/wire";
import { InboxButton } from "../views/inbox/InboxButton";
import { openJukeboxMenu } from "../views/jukebox/jukeboxMenu";
import { toggleSettings } from "../views/settings/SettingsView";
import { CommandPalette } from "./CommandPalette";
import { routeGlobalKey } from "./keyRouting";
import { Bubble } from "./kit/bubble";
import { Overlays } from "./kit/Dialogs";
import { Icon } from "./kit/Icon";
import { Notices, showNotice } from "./kit/notice";
import { PairAgain } from "./pairing/PairAgain";
import { useValue } from "./reactive";
import { Sidebar } from "./Sidebar";
import { StatusBar } from "./statusbar/StatusBar";
import { TopBarContext } from "./TopBarContext";
import { UsageWidget } from "./topbar/UsageWidget";
import { WorkspaceView } from "./WorkspaceView";

export function App() {
  const app = useApp();
  const status = useValue(app.hub.status);
  const layers = useValue(app.services.preferences.layers);
  const unpaired = () => {
    const current = status();
    return current.kind === "unpaired" ? current : undefined;
  };
  const keysOf = (command: string) => {
    const keys = app.commands.keysFor(command);
    return keys.length ? ` (${keys[0]})` : "";
  };
  const sidebarVisible = useValue(app.workspace.sidebarVisible);
  const [toolsOpen, setToolsOpen] = createSignal(false);
  // The narrow-screen toggles keep focus where it is, so an open soft keyboard stays up.
  const keepFocus = (event: MouseEvent) => event.preventDefault();

  // A terminal program's clipboard write that no recent input explains, or that the
  // browser refused without a gesture, waits for a click.
  onSettled(() =>
    app.hub.clipboardRequest.subscribe((request) => {
      if (!request) return;
      const size = request.text.length === 1 ? "1 character" : `${request.text.length} characters`;
      showNotice(`${request.name} wants to copy ${size} to the clipboard`, "info", {
        label: "Copy",
        run: () => {
          request.accept().catch((error: unknown) => {
            showNotice(`clipboard write failed: ${describeError(error)}`, "danger");
          });
        },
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

  // A quiet pick from the floating sidebar lasts until the next press elsewhere or key:
  // a tap on a terminal raises the keyboard itself, and a key brings focus back.
  onSettled(() => {
    const onPress = (event: PointerEvent) => {
      if (!(event.target instanceof Element && event.target.closest(".sidebar"))) app.workspace.quietFocus.set(false);
    };
    const onKey = () => {
      if (!app.workspace.quietFocus.get()) return;
      app.workspace.quietFocus.set(false);
      app.workspace.requestFocus();
    };
    window.addEventListener("pointerdown", onPress, { capture: true });
    window.addEventListener("keydown", onKey, { capture: true });
    return () => {
      window.removeEventListener("pointerdown", onPress, { capture: true });
      window.removeEventListener("keydown", onKey, { capture: true });
    };
  });

  return (
    <div class="app">
      <div class="body">
        <Show when={sidebarVisible()}>
          <Sidebar />
        </Show>
        {/* The sidebar runs full height; the top bar heads the workspace column only. */}
        <div class="workspace-column">
          <header class="topbar">
            <button
              type="button"
              class="topbar-button topbar-narrow topbar-sidebar"
              aria-label={sidebarVisible() ? "Hide sidebar" : "Show sidebar"}
              aria-expanded={sidebarVisible() ? "true" : "false"}
              title={sidebarVisible() ? "Hide sidebar" : "Show sidebar"}
              onMouseDown={keepFocus}
              onClick={() => app.workspace.toggleSidebar()}
            >
              <Icon slot="menu" />
            </button>
            <TopBarContext />
            {/* Inline on wide screens; the floating second row on narrow ones. */}
            <div class={["topbar-tools", { open: toolsOpen() }]}>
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
                  title={`Board${keysOf("board.toggle")}`}
                  onClick={() => app.commands.run("board.toggle")}
                >
                  <Icon slot="board" />
                </button>
              </Show>
              <button
                type="button"
                class="topbar-button"
                aria-label="Flows"
                title={`Flows${keysOf("flows.toggle")}`}
                onClick={() => app.commands.run("flows.toggle")}
              >
                <Icon slot="flows" />
              </button>
              <InboxButton keys={keysOf("inbox.toggle")} />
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
            </div>
            <button
              type="button"
              class={["topbar-button", "topbar-narrow", "topbar-more", { active: toolsOpen() }]}
              aria-label="Tools"
              aria-expanded={toolsOpen() ? "true" : "false"}
              title={toolsOpen() ? "Hide tools" : "Show tools"}
              onMouseDown={keepFocus}
              onClick={() => setToolsOpen(!toolsOpen())}
            >
              <Icon slot="ellipsis" />
            </button>
          </header>
          <main class={["main", { offline: status().kind !== "connected" }]}>
            <WorkspaceView />
            {/* Drafts survive a lost pairing: the prompt covers the panes, never replaces them. */}
            <Show when={unpaired()}>{(state) => <PairAgain end={state().end} />}</Show>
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
