//! Top bar context: the focused session's state icon, name and
//! title, the focused view's icon and title, or the session count and daemon status
//! when nothing is open. File readers show their file instead of their session
//! (`readerStatus.ts`). Right-click opens the item's sidebar menu.
//! The browser tab title follows the same item.

import { createEffect, Match, Show, Switch } from "solid-js";
import { useApp } from "../app/context";
import { visibleAgentState } from "../app/services/sessions";
import { rowSummary } from "../sidebar/agents/agentModel";
import { viewNodeId } from "../sidebar/tree/nodes";
import { viewCollection } from "../sidebar/tree/policy";
import { sessionMenuItems } from "../views/agents/sessionActions";
import { viewMenuItems } from "../views/browse/OpenFiles";
import { readerStatus, soleMainCheckout } from "../views/readers/readerStatus";
import { viewDefinition } from "../views/registry";
import { AgentFace } from "./faces/AgentFace";
import { Icon } from "./kit/Icon";
import { openMenu } from "./kit/overlay";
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
  const scopes = useValue(app.services.projects.knownScopes);
  const selected = useValue(app.services.projects.selected);
  /** A file reader pane: what it shows, not the session that shows it. */
  const reader = () => {
    const current = pane();
    if (!current) return null;
    const scope = scopes().find(({ key }) => key === current.props.scope);
    return readerStatus(current.view, current.props, {
      scope,
      soleMain: soleMainCheckout(scope, selected()),
      session: current.props.session,
    });
  };
  /** A host shell or errand outside the main checkout names its checkout. */
  const checkout = () => {
    const current = session();
    if (!current || !(current.host || current.ephemeral) || !current.worktree || current.worktree === "main") return "";
    return (
      scopes().find(({ project, worktree }) => project === current.project && worktree === current.worktree)?.name ??
      current.worktree
    );
  };
  // Count every listed session here.
  const count = () => sessions().length;
  const menu = (event: MouseEvent) => {
    const current = pane();
    if (!current) return;
    const status = reader();
    if (status) {
      event.preventDefault();
      const node = {
        kind: "view" as const,
        id: viewNodeId(current.id),
        paneId: current.id,
        view: current.view,
        props: current.props,
        collection: viewCollection(current.view, current.props) ?? "files",
        pinned: current.props.pinned === "1",
        shown: true,
      };
      openMenu(event.clientX, event.clientY, viewMenuItems(app, node));
      return;
    }
    if (current.view === "terminal") {
      const entry = session();
      if (!entry) return;
      event.preventDefault();
      openMenu(event.clientX, event.clientY, sessionMenuItems(app, entry));
    }
  };

  // The browser tab names the same item, then the daemon host: tabs on several
  // daemons or items stay apart.
  const host = useValue(app.hub.health);
  const liveTitles = useValue(app.hub.terminalTitles);
  const listedTitles = useValue(app.hub.listedTitles);
  const tabTitle = () => {
    const current = pane();
    const name =
      reader()?.title ??
      session()?.name ??
      (current ? (viewDefinition(current.view)?.title(current.props) ?? current.view) : "");
    const hostname = host()?.hostname ?? "";
    return [name, hostname, "SlopWorld"].filter(Boolean).join(" · ");
  };
  createEffect(tabTitle, (title) => {
    document.title = title;
  });

  return (
    <span
      class={[
        "topbar-context",
        {
          centered: preferences().device.statusbarSummaryPosition === "center",
          // The navigation already names a wide screen's page.
          "nav-named": ["inbox", "tasks", "board", "flows", "browse", "library"].includes(pane()?.view ?? ""),
        },
      ]}
      aria-live="polite"
      onContextMenu={menu}
      title={reader()?.tooltip}
    >
      <Switch>
        <Match when={reader()}>
          {(status) => (
            <>
              <span class={["topbar-mark", `reader-${status().action}`]} aria-hidden="true">
                <Icon slot={status().icon} />
              </span>
              <span class="topbar-name">{status().title}</span>
              <Show when={status().context || status().mainRoot}>
                <span class="topbar-tail">
                  <Show when={status().mainRoot}>
                    <span class="topbar-root" title="Main checkout">
                      <Icon slot="root" />
                    </span>
                  </Show>
                  {status().context}
                </span>
              </Show>
            </>
          )}
        </Match>
        <Match when={session()}>
          {(current) => {
            const state = () => visibleAgentState(current());
            return (
              <>
                <span class={["topbar-mark", state()]} title={state()} role="img" aria-label={state()}>
                  <Show when={!current().host} fallback={<Icon slot="terminal" />}>
                    <AgentFace seed={current().id || current().name} />
                  </Show>
                </span>
                <span class="topbar-name">{current().name}</span>
                <span class="topbar-tail">
                  {[
                    rowSummary(
                      current(),
                      host()?.hostname ?? "",
                      liveTitles().get(current().name) || listedTitles().get(current().name),
                    ) || state(),
                    checkout(),
                  ]
                    .filter(Boolean)
                    .join(" · ")}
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
            {count()} agent{count() === 1 ? "" : "s"}
          </span>
        </Match>
        <Match when={true}>
          <span class="topbar-tail">daemon {status().kind}</span>
        </Match>
      </Switch>
    </span>
  );
}
