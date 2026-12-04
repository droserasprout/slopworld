//! Keyboard shortcut reference (mod `ShortcutHelpView`): live bindings from the
//! command registry plus the built-in keys that do not go through it.

import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import type { AppContext } from "../../app/context";
import { useApp } from "../../app/context";
import type { ViewDefinition } from "../registry";
import "./help.css";

export const helpView: ViewDefinition = {
  id: "help",
  icon: "keyboard",
  title: () => "Keyboard shortcuts",
  component: ShortcutHelpView,
};

/** `?` opens the reference, or closes it when it is the focused pane. */
export function toggleHelp(app: AppContext): void {
  const pane = app.workspace.focusedPane();
  if (pane?.view === "help") app.workspace.close(pane.id);
  else app.workspace.open("help", {}, { reuseBy: [] });
}

const builtIn: readonly { title: string; rows: readonly [string, string][] }[] = [
  {
    title: "Sidebar (tree focused)",
    rows: [
      ["Up / Down, Home / End", "Move the cursor"],
      ["Left / Right, Enter", "Fold or unfold a project; Enter opens a session"],
      ["T", "Open terminal"],
      ["S", "Start or stop"],
      ["R", "Resume stopped conversation"],
      ["E", "Edit agent"],
      ["D", "Duplicate agent"],
      ["L", "Label session"],
      ["Delete", "Remove session"],
    ],
  },
  {
    title: "Workspace tree",
    rows: [
      ["Click", "Show a session or pane (Ctrl+click: new pane)"],
      ["Double-click", "Keep a file preview open (pin)"],
      ["Middle-click", "Close the row's pane; sessions keep running"],
      ["Delete (pane row)", "Close the pane"],
    ],
  },
  {
    title: "Terminal",
    rows: [
      ["Shift+Escape", "Close the focused pane"],
      ["Ctrl+C", "Copy selection, or send SIGINT"],
      ["Ctrl+V", "Paste"],
      ["Shift+PgUp / Shift+PgDn", "Scroll history (primary screen)"],
      ["Ctrl+click", "Open a URL or file menu"],
      ["Middle-click", "Paste the PRIMARY selection"],
    ],
  },
];

function ShortcutHelpView() {
  const app = useApp();
  const [revision, setRevision] = createSignal(0);
  onSettled(() => app.commands.subscribe(() => setRevision((value) => value + 1)));
  const categories = createMemo(() => {
    revision();
    const grouped = new Map<string, [string, string][]>();
    for (const command of app.commands.list()) {
      const keys = app.commands.keysFor(command.id);
      if (!keys.length || command.hidden) continue;
      const category = command.category ?? "General";
      grouped.set(category, [...grouped.get(category) ?? [], [keys.join(", "), command.title]]);
    }
    // The ten position commands are hidden; describe them as one row.
    grouped.set("Sessions", [...grouped.get("Sessions") ?? [], ["Alt+1..9, Alt+0", "Select a session by its position in the Agents tree"]]);
    return [...grouped].sort(([a], [b]) => a.localeCompare(b));
  });

  return (
    <section class="help-view">
      <h1>Keyboard shortcuts</h1>
      <p class="help-note">Rebind commands in Settings → Keybindings. Press ? outside a terminal to open or close this page.</p>
      <div class="help-groups">
        <For each={categories()}>{([category, rows]) => (
          <HelpGroup title={category} rows={rows} />
        )}</For>
        <For each={builtIn}>{(group) => <HelpGroup title={group.title} rows={group.rows} />}</For>
      </div>
    </section>
  );
}

function HelpGroup(props: { title: string; rows: readonly (readonly [string, string])[] }) {
  return (
    <section class="help-group" aria-label={props.title}>
      <h2>{props.title}</h2>
      <dl>
        <For each={props.rows}>{([keys, action]) => (
          <>
            <dt><Show when={keys} fallback="—"><kbd>{keys}</kbd></Show></dt>
            <dd>{action}</dd>
          </>
        )}</For>
      </dl>
    </section>
  );
}
