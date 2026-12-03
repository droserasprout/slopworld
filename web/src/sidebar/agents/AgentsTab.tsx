//! Session groups, live status, selection, and per-session actions.

import { For, Show } from "solid-js";
import { currentApp, useApp, type AppContext } from "../../app/context";
import { visibleAgentState } from "../../app/services/sessions";
import { AgentStatusBadge } from "../../views/agents/AgentStatus";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { Button, Status } from "../../ui/kit/Fields";
import { confirmAction, openMenu, type MenuItem } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { openLabelDialog, openShellDialog, openTrashDialog } from "../../views/agents/SessionDialogs";
import { openSessionEditor } from "../../views/agents/SessionEditor";
import { canAct, runSessionAction, showActionError } from "../../views/agents/sessionUi";
import { openTaskConversation } from "../../views/agents/TaskViews";
import type { SidebarTab } from "../registry";

const groups = ["Agents", "Host shells", "Workers", "Errands"] as const;

function sessionGroup(session: SessionView): typeof groups[number] {
  if (session.worker?.enabled) return "Workers";
  if (session.ephemeral && (!session.host || session.intent || session.launch?.cmd)) return "Errands";
  return session.host ? "Host shells" : "Agents";
}

export function openSession(name: string, newTab: boolean): void {
  const { workspace } = currentApp();
  if (newTab) workspace.open("terminal", { session: name });
  else workspace.show("terminal", { session: name });
}

export function removeSession(app: AppContext, session: SessionView): void {
  const action = session.host ? "Remove shell" : "Delete agent";
  const message = session.host
    ? `Remove ${session.name} and end its shell if it is running?`
    : `Delete ${session.name} and move its private state to trash?`;
  confirmAction(action, message, action, () => {
    void app.services.sessions.remove(session).catch((error) => showActionError(action, error));
  }, true);
}

function sessionMenu(app: AppContext, session: SessionView, x: number, y: number): void {
  const editable = !session.ephemeral && !session.host && !session.worker?.enabled;
  const items: MenuItem[] = [
    { label: "Open in new tab", run: () => openSession(session.name, true) },
    { separator: true, label: "" },
    ...(["start", "resume", "stop", "restart"] as const).map((action) => ({
      label: action.charAt(0).toUpperCase() + action.slice(1),
      disabled: !canAct(session, action),
      run: () => runSessionAction(app, session, action),
    })),
    { separator: true, label: "" },
  ];
  if (editable) {
    items.push(
      { label: "Edit or rename", run: () => openSessionEditor(session) },
      { label: "Duplicate agent", run: () => openSessionEditor(session, "duplicate") },
    );
  }
  const taskId = session.worker?.taskId;
  if (taskId) items.push({ label: "Open assignment", run: () => openTaskConversation(app, taskId) });
  items.push({ label: "Change label", run: () => openLabelDialog(session) });
  if (editable || session.host || session.worker?.durable) {
    items.push({
      label: session.host ? "Remove shell" : "Delete agent",
      disabled: !session.host && session.runtime?.alive,
      danger: true,
      run: () => removeSession(app, session),
    });
  }
  openMenu(x, y, items);
}

function AgentsTab() {
  const app = useApp();
  const catalog = app.services.sessions.catalog;
  const sessions = useValue(catalog.value);
  const sessionState = (session: SessionView) => visibleAgentState(session);
  const error = useValue(catalog.error);
  const loading = useValue(catalog.loading);
  const layout = useValue(app.workspace.layout);
  const focused = useValue(app.workspace.focused);
  const layers = useValue(app.services.preferences.layers);

  const filtered = () => (sessions() ?? []).filter((session) => {
    const state = sessionState(session);
    const filter = layers().device.sidebarAgentStatus;
    if (session.host || !Array.isArray(filter)) return true;
    if (filter.includes("active") && state === "working") return true;
    return filter.includes(state);
  });

  const selected = () => {
    layout();
    focused();
    const current = app.workspace.focusedPane();
    return current?.view === "terminal" ? current.props.session : undefined;
  };

  return (
    <div class="agent-sidebar">
      <div class="agent-toolbar">
        <Button kind="primary" onClick={() => openSessionEditor()}>New agent</Button>
        <Button onClick={openShellDialog}>New shell</Button>
        <Button onClick={openTrashDialog}>Trash</Button>
      </div>
      <Status busy={loading() && !sessions()} error={error()} />
      <Show when={sessions() && filtered().length === 0}>
        <p class="agent-empty">No sessions</p>
      </Show>
      <For each={groups}>{(group) => {
        const rows = () => filtered().filter((session) => sessionGroup(session) === group);
        return (
          <Show when={rows().length}>
            <section aria-label={group}>
              <h3 class="agent-group">{group}</h3>
              <ul class="session-list">
                <For each={rows()} keyed={(session) => session.name}>{(session) => (
                  <li class="agent-session-row" onContextMenu={(event) => {
                    event.preventDefault();
                    sessionMenu(app, session(), event.clientX, event.clientY);
                  }}>
                    <button
                      type="button"
                      class={["session", sessionState(session()), { selected: selected() === session().name }]}
                      onClick={(event) => openSession(session().name, event.ctrlKey || event.metaKey)}
                      onAuxClick={(event) => { if (event.button === 1) openSession(session().name, true); }}
                      title={session().runtime?.title || session().name}>

                      <span class="session-text">
                        <span class="session-name">{session().label || session().name}</span>
                        <Show when={session().project || session().runtime?.title}>
                          <span class="session-detail">
                            {[session().project, session().worktreeName, session().runtime?.title]
                              .filter((value) => value && value !== session().label).join(" · ")}
                          </span>
                        </Show>
                      </span>
                      <Show when={layers().device.agentIndicators !== false && session().launch?.autostart}>
                        <span title="Starts with the daemon" aria-label="Autostart">↥</span>
                      </Show>
                      <Show when={layers().device.agentIndicators !== false && session().launch?.network === "host"}>
                        <span title="Host network" aria-label="Host network">⌁</span>
                      </Show>
                      <AgentStatusBadge session={session()} />
                      <Show when={layers().shared.terminalBell !== false && session().runtime?.bell}><span class="agent-attention" title="Terminal bell" aria-label="Terminal bell">●</span></Show>
                    </button>
                    <button type="button" class="agent-more" aria-label={`Actions for ${session().name}`}
                      onClick={(event) => {
                        const anchor = event.currentTarget.getBoundingClientRect();
                        sessionMenu(app, session(), anchor.left, anchor.bottom);
                      }}>⋯</button>
                  </li>
                )}</For>
              </ul>
            </section>
          </Show>
        );
      }}</For>
    </div>
  );
}

export const agentsTab: SidebarTab = {
  id: "agents",
  title: "Agents",
  icon: "☺",
  key: "F1",
  order: 1,
  component: () => <AgentsTab />,
};
