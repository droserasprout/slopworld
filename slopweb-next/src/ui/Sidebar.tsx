//! Session list. Selection is owned by the app; this view only reports clicks.

import { For, Show } from "solid-js";
import type { SessionView } from "../protocol/gen/slopworld_pb";

export function sessionState(session: SessionView): "working" | "idle" | "down" {
  const state = session.runtime?.state;
  if (!session.runtime?.alive) return "down";
  return state === "working" ? "working" : "idle";
}

export function Sidebar(props: {
  sessions: readonly SessionView[];
  selected: string | null;
  onSelect: (name: string) => void;
}) {
  return (
    <nav class="sidebar">
      <header class="sidebar-title">Sessions</header>
      <ul class="session-list">
        <For each={props.sessions} keyed={(s) => s.name} fallback={<li class="empty">No sessions</li>}>
          {(session) => (
            <li>
              <button
                type="button"
                class={["session", sessionState(session()), { selected: props.selected === session().name }]}
                onClick={() => props.onSelect(session().name)}
                title={session().runtime?.title || session().name}
              >
                <span class="state-dot" />
                <span class="session-text">
                  <span class="session-name">{session().label || session().name}</span>
                  <Show when={session().project || session().runtime?.title}>
                    <span class="session-detail">
                      {[session().project, session().runtime?.title].filter(Boolean).join(" · ")}
                    </span>
                  </Show>
                </span>
              </button>
            </li>
          )}
        </For>
      </ul>
    </nav>
  );
}
