//! Top bar context (mod `TopBar.Status`): the focused session's state icon, name and
//! title, the focused view's icon and title, or the session count and daemon status
//! when nothing is open. Right-click opens the item's sidebar menu (`StatusMenu`).
//! The browser tab title follows the same item.

import { createEffect, Match, Show, Switch } from "solid-js";
import { useApp } from "../app/context";
import { visibleAgentState } from "../app/services/sessions";
import { rowSummary } from "../sidebar/agents/agentModel";
import { viewDefinition } from "../views/registry";
import { readerRowMenu } from "../views/files/FileMenu";
import { sessionMenuItems } from "../views/agents/sessionActions";
import { openMenu } from "./kit/overlay";
import { Icon } from "./kit/Icon";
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
  // The mod counts every listed session here.
  const count = () => sessions().length;
  const menu = (event: MouseEvent) => {
    const current = pane();
    if (!current) return;
    if (current.view === "terminal") {
      const entry = session();
      if (!entry) return;
      event.preventDefault();
      openMenu(event.clientX, event.clientY, sessionMenuItems(app, entry));
      return;
    }
    const scope = app.services.projects.knownScopes.get().find(({ key }) => key === current.props.scope);
    if (current.view !== "reader" || !scope || !current.props.path) return;
    event.preventDefault();
    const collection = current.props.source === "search" ? "search" : "files";
    openMenu(event.clientX, event.clientY, readerRowMenu(app, { scope, path: current.props.path },
      { line: Number(current.props.line) || undefined, collection, nativeSource: true }));
  };

  // The browser tab names the same item, then the daemon host: tabs on several
  // daemons or items stay apart.
  const host = useValue(app.hub.health);
  const liveTitles = useValue(app.hub.terminalTitles);
  const tabTitle = () => {
    const current = pane();
    const name = session()?.name ?? (current ? viewDefinition(current.view)?.title(current.props) ?? current.view : "");
    const hostname = host()?.hostname ?? "";
    return [name, hostname, "SlopWorld"].filter(Boolean).join(" · ");
  };
  createEffect(tabTitle, (title) => { document.title = title; });

  return (
    <span class={["topbar-context", { centered: preferences().device.statusbarSummaryPosition === "center",
      "clock-centered": preferences().device.statusbarClockPosition === "center" }]} aria-live="polite"
      onContextMenu={menu}>
      <Switch>
        <Match when={session()}>
          {(current) => {
            const state = () => visibleAgentState(current());
            return (
              <>
                <span class={["topbar-mark", state()]} title={state()} role="img" aria-label={state()}>
                  <Icon slot={current().host ? "terminal" : "agents"} />
                </span>
                <span class="topbar-name">{current().name}</span>
                <span class="topbar-tail">{rowSummary(current(), host()?.hostname ?? "", liveTitles().get(current().name)) || state()}</span>
              </>
            );
          }}
        </Match>
        <Match when={pane()}>
          {(current) => {
            const definition = () => viewDefinition(current().view);
            return (
              <>
                <Show when={definition()?.icon}>{(icon) => <span class="topbar-mark"><Icon slot={icon()} /></span>}</Show>
                <span class="topbar-name">{definition()?.title(current().props) ?? current().view}</span>
                <Show when={definition()?.tooltip?.(current().props)}>
                  {(tip) => <span class="topbar-tail">{tip()}</span>}
                </Show>
              </>
            );
          }}
        </Match>
        <Match when={status().kind === "connected"}>
          <span class="topbar-tail">{count()} agent{count() === 1 ? "" : "s"}</span>
        </Match>
        <Match when={true}>
          <span class="topbar-tail">daemon {status().kind}</span>
        </Match>
      </Switch>
    </span>
  );
}
