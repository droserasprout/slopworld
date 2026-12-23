//! Under a terminal on a narrow screen: the running agents by name and title, one tap away.

import { createEffect, createMemo, For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { visibleAgentState } from "../../app/services/sessions";
import { openSession } from "../../sidebar/agents/AgentsTree";
import { rowSummary } from "../../sidebar/agents/agentModel";
import { pickFromSidebar } from "../../sidebar/floating";
import { flatten, sessionOrder } from "../../sidebar/tree/nodes";
import { agentTree } from "../../sidebar/tree/policy";
import { AgentFace } from "../faces/AgentFace";
import { Icon } from "../kit/Icon";
import { useValue } from "../reactive";

export function AgentStrip() {
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  const titles = useValue(app.hub.listedTitles);
  const health = useValue(app.hub.health);
  const layout = useValue(app.workspace.layout);
  const focused = useValue(app.workspace.focused);
  const visible = useValue(app.services.projects.projectFilter);
  let strip!: HTMLElement;
  const running = createMemo(() => {
    visible();
    const order = sessionOrder(
      flatten(
        agentTree({
          sessions: sessions().filter((session) => session.runtime?.alive),
          projects: [],
          projectVisible: app.services.projects.projectVisibility(),
        }),
        new Set(),
      ),
    );
    return order.flatMap((name) => sessions().find((session) => session.name === name) ?? []);
  });
  const current = () => {
    layout();
    focused();
    const pane = app.workspace.focusedPane();
    return pane?.view === "terminal" ? pane.props.session : undefined;
  };
  createEffect(current, () => {
    requestAnimationFrame(() =>
      strip?.querySelector('[aria-current="true"]')?.scrollIntoView({ block: "nearest", inline: "nearest" }),
    );
  });
  return (
    <Show when={current()}>
      <nav class="agent-strip" aria-label="Running agents" ref={strip}>
        <For each={running()} keyed={(session) => session.name}>
          {(session) => (
            <button
              type="button"
              class={["agent-chip", visibleAgentState(session())]}
              aria-current={session().name === current() ? "true" : undefined}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() => pickFromSidebar(app, () => openSession(session().name, false))}
            >
              <span class={["tree-badge", visibleAgentState(session())]}>
                <Show when={!session().host} fallback={<Icon slot="terminal" />}>
                  <AgentFace seed={session().id || session().name} />
                </Show>
              </span>
              <span class="agent-chip-text">
                <span class="agent-chip-name">{session().name}</span>
                <span class="agent-chip-title">
                  {rowSummary(session(), health()?.hostname ?? "", titles().get(session().name)) ||
                    visibleAgentState(session())}
                </span>
              </span>
            </button>
          )}
        </For>
      </nav>
    </Show>
  );
}
