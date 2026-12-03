//! Application shell: top bar, sidebar, workspace and global key routing.

import { For, Match, onSettled, Show, Switch } from "solid-js";
import { Dynamic } from "@solidjs/web";
import { useApp } from "../app/context";
import { sidebarTab, sidebarTabs } from "../sidebar/registry";
import { openSettings } from "../views/settings/SettingsView";
import { WorkspaceAlerts, WorkspaceClock } from "../views/settings/WorkspacePreferences";
import { chordOf, normalizeChord } from "../workspace/commands";
import { CommandPalette } from "./CommandPalette";
import { Overlays } from "./kit/Dialogs";
import { useValue } from "./reactive";
import { UsageStatusbar } from "./statusbar/UsageStatusbar";
import { WorkspaceView } from "./WorkspaceView";

export function App() {
  const app = useApp();
  const status = useValue(app.hub.status);
  const health = useValue(app.hub.health);
  const tab = useValue(app.workspace.sidebarTab);
  const sidebarVisible = useValue(app.workspace.sidebarVisible);

  const sidebarOpen = () => sidebarVisible();

  // Global chords run in the capture phase so they win over focused inputs and
  // terminals. Everything unbound reaches the focused element untouched.
  onSettled(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLElement && e.target.matches("[data-keybinding]")) return;
      const chord = chordOf(e);
      if (!chord) return;
      const normal = normalizeChord(chord);
      if (app.workspace.paletteOpen.get() && !app.commands.keysFor("workspace.palette").includes(normal)) return;
      const command = app.commands.resolve(normal);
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
      <header class="topbar">
        <span class="brand">SlopWorld</span>
        <span class="host">
          {health()?.hostname ?? ""}
          <Show when={health()?.version}>{(version) => <span class="version"> · slopd {version()}</span>}</Show>
        </span>
        <button type="button" class="topbar-button" onClick={() => app.workspace.paletteOpen.set(true)} title="Command palette (Ctrl+`)">
          ⌘
        </button>
        <WorkspaceClock />
        <span class={["status", status().kind]}>
          <Switch>
            <Match when={status().kind === "connected"}>connected</Match>
            <Match when={status().kind === "connecting"}>connecting…</Match>
            <Match when={status().kind === "offline"}>offline — {(status() as { reason: string }).reason}</Match>
            <Match when={status().kind === "stopped"}>stopped</Match>
          </Switch>
        </span>
      </header>
      <div class="body">
        <nav class="activity" aria-label="Sidebar tabs">
          <For each={sidebarTabs()} keyed={(t) => t.id}>
            {(t) => (
              <button
                type="button"
                class={["activity-button", { active: sidebarOpen() && tab() === t().id }]}
                title={t().key ? `${t().title} (${t().key})` : t().title}
                aria-label={t().title}
                aria-expanded={sidebarOpen() && tab() === t().id ? "true" : "false"}
                onClick={() => app.workspace.showSidebarTab(t().id)}>
                {t().icon}
              </button>
            )}
          </For>
          <button type="button" class="activity-button settings-button" title="Settings" aria-label="Settings"
            onClick={() => openSettings(app)}>⚙</button>
        </nav>
        <Show when={sidebarOpen()}>
          <aside class="sidebar">
            <header class="sidebar-title">
              {sidebarTab(tab()).title}
            </header>
            <div class="sidebar-content">
              <Dynamic component={sidebarTab(tab()).component} />
            </div>
          </aside>
        </Show>
        <main class={["main", { offline: status().kind !== "connected" }]}>
          <WorkspaceView />
        </main>
      </div>
      <UsageStatusbar />
      <WorkspaceAlerts />
      <CommandPalette />
      <Overlays />
    </div>
  );
}
