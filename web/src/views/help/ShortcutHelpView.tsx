//! Keyboard shortcut reference: live bindings from the
//! command registry plus the built-in keys that do not go through it.

import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import type { AppContext } from "../../app/context";
import { useApp } from "../../app/context";
import { shortcutLabel } from "../../workspace/commands";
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

// Built-in keys that do not go through the command registry.
const builtIn: readonly { title: string; rows: readonly [string, string][] }[] = [
  {
    title: "Built-in · Navigation",
    rows: [
      ["Ctrl+screen key", "Focus that screen’s last target using its current binding"],
      ["Up / Down, Home / End", "Move the cursor in the agent list"],
      ["Left / Right, Enter", "Fold or unfold a project; Enter opens a session"],
      ["Middle-click (session row)", "Stop a running session, or remove a stopped one"],
      ["Double-click (file row)", "Keep a file preview open"],
    ],
  },
  {
    title: "Built-in · Terminal",
    rows: [
      ["Escape", "Forward to the agent in the active terminal pane"],
      ["Shift+Enter", "Newline in compatible apps; Enter in shells"],
      ["Ctrl+C", "Copy selected text. Without a selection, send SIGINT."],
      ["Ctrl+V", "Paste clipboard text"],
      ["Middle-click", "Paste the PRIMARY selection"],
      ["Shift+PgUp / Shift+PgDn", "Scroll terminal history on the primary screen"],
      ["Shift+Alt+A/S/Z/X/N/0..9", "Forward the Alt shortcut to the process without Shift"],
      ["Ctrl+click", "Open a URL or a card, or navigate to a file"],
      ["Right-click", "Open the terminal context menu"],
      ["Double-click", "Select a word"],
      ["Triple-click", "Select a line"],
      ["Mouse wheel", "Scroll history, or send arrows in an application"],
    ],
  },
  {
    title: "Built-in · Interface",
    rows: [
      ["?", "Open help from the workspace background, or leave help"],
      ["Escape", "Leave help and return to the workspace"],
    ],
  },
];

// By key, numbers in order (F2 before F10), then by action.
const byKey = ([a, actionA]: [string, string], [b, actionB]: [string, string]) =>
  a.localeCompare(b, undefined, { numeric: true, sensitivity: "base" }) || actionA.localeCompare(actionB);

function ShortcutHelpView() {
  const app = useApp();
  const [revision, setRevision] = createSignal(0);
  onSettled(() => app.commands.subscribe(() => setRevision((value) => value + 1)));
  // Escape leaves help for the workspace,
  // unless a dialog, menu or the palette is taking it.
  onSettled(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.ctrlKey || event.altKey || event.shiftKey) return;
      if (document.querySelector("[role=dialog], [role=menu]") || app.workspace.paletteOpen.get()) return;
      const pane = app.workspace.focusedPane();
      if (pane?.view !== "help") return;
      event.preventDefault();
      app.workspace.close(pane.id);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });
  // Configurable groups come from live bindings, one per category ("Configurable · ...").
  const categories = createMemo(() => {
    revision();
    const grouped = new Map<string, [string, string][]>();
    for (const command of app.commands.list()) {
      const keys = app.commands.keysFor(command.id);
      // The ten position commands read better as one row.
      if (!keys.length || command.id.startsWith("session.position.")) continue;
      const category = command.category ?? "General";
      grouped.set(category, [...(grouped.get(category) ?? []), [keys.map(shortcutLabel).join(", "), command.title]]);
    }
    const positions = app.commands.keysFor("session.position.1");
    if (positions.length) {
      grouped.set("Navigation", [
        ...(grouped.get("Navigation") ?? []),
        ["Alt+1..9, Alt+0", "Select a session by its position in the agent list, workers not counted"],
      ]);
    }
    return [...grouped]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([category, rows]) => [`Configurable · ${category}`, rows.sort(byKey)] as const);
  });

  return (
    <section class="help-view">
      <div class="help-band">
        <h1>Keyboard shortcuts</h1>
        <p class="help-note">
          Rebind configurable keys in Settings › Keyboard. Press ? outside a terminal or field to open or leave this
          page.
        </p>
        {/* One key column for every group, so the actions line up. */}
        <div class="help-groups">
          <For each={categories()}>{([category, rows]) => <HelpGroup title={category} rows={rows} />}</For>
          <For each={builtIn}>{(group) => <HelpGroup title={group.title} rows={group.rows} />}</For>
        </div>
      </div>
    </section>
  );
}

function HelpGroup(props: { title: string; rows: readonly (readonly [string, string])[] }) {
  return (
    <section class="help-group" aria-label={props.title}>
      <h2>{props.title}</h2>
      <dl>
        <For each={props.rows}>
          {([keys, action]) => (
            <>
              <dt>
                <Show when={keys} fallback="—">
                  <kbd>{keys}</kbd>
                </Show>
              </dt>
              <dd>{action}</dd>
            </>
          )}
        </For>
      </dl>
    </section>
  );
}
