//! A terminal pane's header: its session's face, name and title, the workers it runs, its
//! menu and Close. Drag it to move the pane.

import { For, Show } from "solid-js";
import { useApp } from "../app/context";
import { visibleAgentState } from "../app/services/sessions";
import { openSession, openSessionMenu } from "../views/agents/sessionActions";
import { PANE_MIME } from "../workspace/drag";
import type { PaneRef } from "../workspace/layout";
import { SessionFace } from "./faces/SessionFace";
import { Icon } from "./kit/Icon";
import { openMenuUnder } from "./kit/overlay";
import { useValue } from "./reactive";
import { useSessionLine } from "./sessionLine";

/** Faces a header shows before the count alone speaks for the rest. */
const FACES = 4;

export function PaneHead(props: { pane: PaneRef }) {
  const app = useApp();
  const name = () => props.pane.props.session ?? "";
  const { session, title, checkout } = useSessionLine(name);
  return (
    <header
      class="pane-head"
      draggable="true"
      onDragStart={(event) => event.dataTransfer?.setData(PANE_MIME, props.pane.id)}
      onMouseDown={() => app.workspace.focus(props.pane.id)}
      onContextMenu={(event) => {
        const current = session();
        if (!current) return;
        event.preventDefault();
        openSessionMenu(app, current, { x: event.clientX, y: event.clientY });
      }}
    >
      <Show when={!session()?.host && session()} fallback={<Icon slot="terminal" />}>
        {(current) => (
          <span
            class={["tree-badge", visibleAgentState(current())]}
            role="img"
            title={visibleAgentState(current())}
            aria-label={visibleAgentState(current())}
          >
            <SessionFace session={current()} />
          </span>
        )}
      </Show>
      <span class="pane-head-name">{name()}</span>
      <span class="pane-head-title">{[title(), checkout()].filter(Boolean).join(" · ")}</span>
      <PaneWorkers parent={name()} />
      <Show when={session()}>
        {(current) => (
          <button
            type="button"
            class="browse-action"
            aria-label={`${name()} menu`}
            title="Actions"
            aria-haspopup="menu"
            onClick={(event) => openSessionMenu(app, current(), event.currentTarget)}
          >
            <Icon slot="ellipsis" class="browse-icon" />
          </button>
        )}
      </Show>
      <button
        type="button"
        class="browse-action"
        aria-label={`Close the ${name()} pane`}
        title="Close this pane; the agent keeps running"
        onClick={() => app.workspace.close(props.pane.id)}
      >
        <Icon slot="cross" class="browse-icon" />
      </button>
    </header>
  );
}

/** The agent's workers by face and state. One opens on a click, several from a menu. */
function PaneWorkers(props: { parent: string }) {
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  const workers = () => sessions().filter(({ worker }) => worker?.enabled && worker.parent === props.parent);
  const open = (anchor: Element) => {
    const [first, ...rest] = workers();
    if (!first) return;
    if (!rest.length) openSession(app, first.name, false);
    else
      openMenuUnder(anchor, () =>
        workers().map((worker) => ({
          label: worker.name,
          detail: visibleAgentState(worker),
          run: () => openSession(app, worker.name, false),
        })),
      );
  };
  const count = () => `${workers().length} worker${workers().length === 1 ? "" : "s"}`;
  return (
    <Show when={workers().length}>
      <button
        type="button"
        class="pane-workers"
        title={workers()
          .map((worker) => `${worker.name}: ${visibleAgentState(worker)}`)
          .join("\n")}
        aria-haspopup={workers().length > 1 ? "menu" : undefined}
        onClick={(event) => open(event.currentTarget)}
      >
        <For each={workers().slice(0, FACES)} keyed={(worker) => worker.name}>
          {(worker) => (
            <span class={["tree-badge", visibleAgentState(worker())]} aria-hidden="true">
              <SessionFace session={worker()} />
            </span>
          )}
        </For>
        {count()}
      </button>
    </Show>
  );
}
