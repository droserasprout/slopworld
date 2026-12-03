//! Top bar context (mod `TopBar`): the focused session's name, state and title, the
//! focused view's title, or the agent count and daemon status when nothing is open.

import { Match, Show, Switch } from "solid-js";
import { useApp } from "../app/context";
import { visibleAgentState } from "../app/services/sessions";
import { viewDefinition } from "../views/registry";
import { useValue } from "./reactive";

export function TopBarContext() {
  const app = useApp();
  const preferences = useValue(app.services.preferences.layers);
  const sessions = useValue(app.hub.sessions);
  const status = useValue(app.hub.status);
  const layout = useValue(app.workspace.layout);
  const focused = useValue(app.workspace.focused);

  const pane = () => {
    layout();
    focused();
    return app.workspace.focusedPane();
  };
  const session = () => {
    const current = pane();
    return current?.view === "terminal" ? sessions().find(({ name }) => name === current.props.session) : undefined;
  };
  const agents = () => sessions().filter((s) => !s.host && !s.ephemeral && !s.worker?.enabled).length;

  return (
    <span class={["topbar-context", { centered: preferences().device.statusbarSummaryPosition === "center",
      "clock-centered": preferences().device.statusbarClockPosition === "center" }]} aria-live="polite">
      <Switch>
        <Match when={session()}>
          {(current) => {
            const state = () => visibleAgentState(current());
            return (
              <>
                <span class={["topbar-dot", state()]} title={state()} aria-label={state()} />
                <span class="topbar-name">{current().name}</span>
                <span class="topbar-tail">{current().label || (current().runtime?.alive && current().runtime?.title) || state()}</span>
              </>
            );
          }}
        </Match>
        <Match when={pane()}>
          {(current) => {
            const definition = () => viewDefinition(current().view);
            return (
              <>
                <span class="topbar-name">{definition()?.title(current().props) ?? current().view}</span>
                <Show when={definition()?.tooltip?.(current().props)}>
                  {(tip) => <span class="topbar-tail">{tip()}</span>}
                </Show>
              </>
            );
          }}
        </Match>
        <Match when={status().kind === "connected"}>
          <span class="topbar-tail">{agents()} agent{agents() === 1 ? "" : "s"}</span>
        </Match>
        <Match when={true}>
          <span class="topbar-tail">daemon {status().kind}</span>
        </Match>
      </Switch>
    </span>
  );
}
