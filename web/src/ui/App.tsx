//! Application shell: the agent list beside the workspace column (top bar with the screens,
//! panes), and global key routing.
//! Narrow screens show one thing at a time: a pane or screen, or the agent list over it, with
//! the navigation in a bottom bar (`shell/BottomBar`).

import { createEffect, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../app/context";
import { narrowScreen } from "../platform/narrow";
import { describeError } from "../protocol/wire";
import { keepKeyboardDown } from "../sidebar/floating";
import { toggleSettings } from "../views/settings/SettingsView";
import { inCode } from "../workspace/layout";
import { CommandPalette } from "./CommandPalette";
import { routeGlobalKey } from "./keyRouting";
import { Bubble } from "./kit/bubble";
import { Overlays } from "./kit/Dialogs";
import { Icon } from "./kit/Icon";
import { Notices, showNotice } from "./kit/notice";
import { PairAgain } from "./pairing/PairAgain";
import { useValue } from "./reactive";
import { Sidebar } from "./Sidebar";
import { AgentStrip } from "./shell/AgentStrip";
import { BottomBar } from "./shell/BottomBar";
import { ScreenTabs } from "./shell/ScreenTabs";
import { useScreenNav } from "./shell/screenNav";
import { TopBarContext } from "./TopBarContext";
import { HostChip } from "./topbar/HostChip";
import { JukeboxButton } from "./topbar/JukeboxButton";
import { PaletteBox } from "./topbar/PaletteBox";
import { UsageWidget } from "./topbar/UsageWidget";
import { WorkspaceView } from "./WorkspaceView";

export function App() {
  const app = useApp();
  const status = useValue(app.hub.status);
  const unpaired = () => {
    const current = status();
    return current.kind === "unpaired" ? current : undefined;
  };
  const sidebarVisible = useValue(app.workspace.sidebarVisible);
  const narrow = useValue(narrowScreen);
  const agentsOpen = useValue(app.workspace.agentsOpen);
  /** The agent list covers the workspace, which then takes no input. */
  const covered = () => narrow() && agentsOpen();
  const nav = useScreenNav();
  const layers = useValue(app.services.preferences.layers);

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
      if (!(event.target instanceof Element && event.target.closest(".sidebar, .agent-strip")))
        app.workspace.quietFocus.set(false);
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

  // The list's filter takes the keyboard as it opens over the workspace (`AgentsTree`). Once it is
  // gone the pane gets it back, unless something else took it meanwhile.
  let wasCovered = false;
  createEffect(covered, (now) => {
    const uncovered = wasCovered && !now;
    wasCovered = now;
    const held = document.activeElement;
    if (!uncovered || app.workspace.paletteOpen.get() || (held && held !== document.body)) return;
    keepKeyboardDown(app);
    untrack(() => app.workspace.requestFocus());
  });

  return (
    <div class="app">
      <div class="body">
        <Show when={narrow() ? agentsOpen() : sidebarVisible()}>
          <Sidebar />
        </Show>
        {/* The sidebar runs full height; the top bar heads the workspace column only. */}
        <div class="workspace-column" inert={covered()}>
          <header class="topbar">
            <button
              type="button"
              class="topbar-button topbar-sidebar"
              aria-label={sidebarVisible() ? "Hide agents" : "Show agents"}
              aria-expanded={sidebarVisible() ? "true" : "false"}
              title={sidebarVisible() ? "Hide agents" : "Show agents"}
              onClick={() => app.workspace.toggleSidebar()}
            >
              <Icon slot="menu" />
            </button>
            <ScreenTabs nav={nav} />
            <BackButton />
            <TopBarContext />
            <Show when={!narrow()}>
              <PaletteBox />
            </Show>
            <div class="topbar-tools">
              <UsageWidget />
            </div>
            {/* One chip at a time: the open agent list of a narrow screen has its own. */}
            <Show when={!covered()}>
              <HostChip />
            </Show>
            <div class="topbar-tools">
              <Show when={layers().device.statusbarJukebox !== false}>
                <JukeboxButton />
              </Show>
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
          </header>
          <main class={["main", { offline: status().kind !== "connected" }]}>
            <WorkspaceView />
            {/* Drafts survive a lost pairing: the prompt covers the panes, never replaces them. */}
            <Show when={unpaired()}>{(state) => <PairAgain end={state().end} />}</Show>
          </main>
        </div>
      </div>
      <Show when={narrow()}>
        <Show when={!agentsOpen()}>
          <AgentStrip />
        </Show>
        <BottomBar nav={nav} />
      </Show>
      <CommandPalette />
      <Notices />
      <Bubble />
      <Overlays />
    </div>
  );
}

/** Screens the navigation does not name (a run, a task, Settings) close from here. */
function BackButton() {
  const app = useApp();
  const layout = useValue(app.workspace.layout);
  const focused = useValue(app.workspace.focused);
  const narrow = useValue(narrowScreen);
  const target = () => {
    layout();
    focused();
    const pane = app.workspace.focusedPane();
    if (!pane) return undefined;
    // One column at a time: a file goes back to the list it was picked from.
    if (inCode(pane)) return narrow() && pane.view !== "browse" ? "list" : undefined;
    return ["task", "flow", "run", "projects", "settings", "help", "jukebox"].includes(pane.view) ? "close" : undefined;
  };
  return (
    <Show when={target()}>
      <button
        type="button"
        class="topbar-button topbar-back"
        aria-label="Back"
        title="Back"
        onClick={() =>
          target() === "list" ? app.workspace.open("browse", {}, { reuseBy: [] }) : app.workspace.close()
        }
      >
        <Icon slot="arrow_left" />
      </button>
    </Show>
  );
}
