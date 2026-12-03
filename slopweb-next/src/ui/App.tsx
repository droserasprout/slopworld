//! Application shell: connection status, session sidebar and one terminal pane.

import { createMemo, createSignal, Match, Show, Switch } from "solid-js";
import type { Hub } from "../hub/hub";
import { Pane } from "./Pane";
import { useValue } from "./reactive";
import { Sidebar } from "./Sidebar";

const SELECTION_KEY = "slopweb-next.selected";

function storedSelection(): string | null {
  try {
    return localStorage.getItem(SELECTION_KEY);
  } catch {
    return null;
  }
}

export function App(props: { hub: Hub }) {
  const status = useValue(props.hub.status);
  const sessions = useValue(props.hub.sessions);
  const health = useValue(props.hub.health);
  const [chosen, setChosen] = createSignal<string | null>(storedSelection());

  // Follow the user's choice while it exists; otherwise the first live session.
  const selected = createMemo(() => {
    const list = sessions();
    const want = chosen();
    if (want && list.some((s) => s.name === want)) return want;
    return (list.find((s) => s.runtime?.alive) ?? list[0])?.name ?? null;
  });

  const select = (name: string) => {
    setChosen(name);
    try {
      localStorage.setItem(SELECTION_KEY, name);
    } catch {
      // Storage is a convenience only.
    }
  };

  return (
    <div class="app">
      <header class="topbar">
        <span class="brand">SlopWorld</span>
        <span class="host">
          {health()?.hostname ?? ""}
          <Show when={health()?.version}>{(version) => <span class="version"> · slopd {version()}</span>}</Show>
        </span>
        <span class={["status", status().kind]}>
          <Switch>
            <Match when={status().kind === "connected"}>connected</Match>
            <Match when={status().kind === "connecting"}>connecting…</Match>
            <Match when={status().kind === "offline"}>
              offline — {(status() as { reason: string }).reason}
            </Match>
            <Match when={status().kind === "stopped"}>stopped</Match>
          </Switch>
        </span>
      </header>
      <div class="workspace">
        <Sidebar sessions={sessions()} selected={selected()} onSelect={select} />
        <main class="main">
          <Show when={selected()} keyed fallback={<div class="placeholder">No session selected</div>}>
            {(name) => <Pane hub={props.hub} name={name} />}
          </Show>
        </main>
      </div>
    </div>
  );
}
