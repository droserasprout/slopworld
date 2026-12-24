//! What the top bar says of the focused pane. On a wide screen terminals and files name
//! themselves in their own headers and the lit navigation names its screens, so only a screen
//! outside it (Settings, a run, a task, Help) is named here. A narrow screen has no pane
//! headers: this is where the session or file is named, with its menu on a long press.
//! The browser tab title follows the focused pane on both.

import { createEffect, Match, Show, Switch } from "solid-js";
import { useApp } from "../app/context";
import { visibleAgentState } from "../app/services/sessions";
import { narrowScreen } from "../platform/narrow";
import { openSessionMenu } from "../views/agents/sessionActions";
import { openReaderMenu, ReaderName, useReaderStatus } from "../views/readers/ReaderTitle";
import { viewDefinition } from "../views/registry";
import { SessionFace } from "./faces/SessionFace";
import { Icon } from "./kit/Icon";
import { useValue } from "./reactive";
import { useSessionLine } from "./sessionLine";

const NAV_NAMED: readonly string[] = ["inbox", "tasks", "board", "flows", "browse", "library"];

export function TopBarContext() {
  const app = useApp();
  const narrow = useValue(narrowScreen);
  const layout = useValue(app.workspace.layout);
  const focused = useValue(app.workspace.focused);
  const status = useValue(app.hub.status);
  const sessions = useValue(app.hub.sessions);
  const health = useValue(app.hub.health);

  const pane = () => {
    layout();
    focused();
    return app.workspace.focusedPane();
  };
  const reader = useReaderStatus(pane);
  const line = useSessionLine(() => {
    const current = pane();
    return current?.view === "terminal" ? current.props.session : undefined;
  });
  const { session } = line;
  const navNamed = () => NAV_NAMED.includes(pane()?.view ?? "");
  /** The pane says it itself. */
  const selfNamed = () => !narrow() && (!pane() || pane()!.view === "terminal" || !!reader() || navNamed());

  const menu = (event: MouseEvent) => {
    const current = pane();
    const entry = session();
    if (!current || !(reader() || entry)) return;
    event.preventDefault();
    const at = { x: event.clientX, y: event.clientY };
    if (reader()) openReaderMenu(app, current, at.x, at.y);
    else openSessionMenu(app, entry!, at);
  };

  // The browser tab names the same item, then the daemon host: tabs on several
  // daemons or items stay apart.
  const tabTitle = () => {
    const current = pane();
    const name =
      reader()?.title ??
      session()?.name ??
      (current ? (viewDefinition(current.view)?.title(current.props) ?? current.view) : "");
    return [name, health()?.hostname ?? "", "SlopWorld"].filter(Boolean).join(" · ");
  };
  createEffect(tabTitle, (title) => {
    document.title = title;
  });

  return (
    <span
      class={["topbar-context", { "nav-named": navNamed() }]}
      aria-live="polite"
      onContextMenu={menu}
      title={selfNamed() ? undefined : reader()?.tooltip}
    >
      <Show when={!selfNamed()}>
        <Switch>
          <Match when={reader()}>{(shown) => <ReaderName status={shown()} />}</Match>
          <Match when={session()}>
            {(current) => {
              const state = () => visibleAgentState(current());
              return (
                <>
                  <span class={["topbar-mark", state()]} title={state()} role="img" aria-label={state()}>
                    <Show when={!current().host} fallback={<Icon slot="terminal" />}>
                      <SessionFace session={current()} />
                    </Show>
                  </span>
                  <span class="topbar-name">{current().name}</span>
                  <span class="topbar-tail">
                    {[line.title() || state(), line.checkout()].filter(Boolean).join(" · ")}
                  </span>
                </>
              );
            }}
          </Match>
          <Match when={pane()}>
            {(current) => {
              const definition = () => viewDefinition(current().view);
              return (
                <>
                  <Show when={definition()?.icon}>
                    {(icon) => (
                      <span class="topbar-mark">
                        <Icon slot={icon()} />
                      </span>
                    )}
                  </Show>
                  <span class="topbar-name">{definition()?.title(current().props) ?? current().view}</span>
                  <Show when={definition()?.tooltip?.(current().props)}>
                    {(tip) => <span class="topbar-tail">{tip()}</span>}
                  </Show>
                </>
              );
            }}
          </Match>
          <Match when={status().kind === "connected"}>
            <span class="topbar-tail">
              {sessions().length} agent{sessions().length === 1 ? "" : "s"}
            </span>
          </Match>
        </Switch>
      </Show>
    </span>
  );
}
