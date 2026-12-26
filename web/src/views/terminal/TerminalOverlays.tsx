//! What a terminal pane draws over its canvas: link hover boxes, the stopped session's
//! actions, the history badge and scrollbar, and the touch action bar.

import { For, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { sessionCommands } from "../agents/sessionActions";
import { HistoryBar } from "./HistoryBar";
import type { TouchBubble } from "./pointer";

export interface HoverBox {
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
}

export interface HoverLink {
  readonly tip: string;
  /** The link's spans in pane coordinates. */
  readonly boxes: readonly HoverBox[];
}

export function LinkHover(props: { link: HoverLink }) {
  return (
    <For each={props.link.boxes}>
      {(box) => (
        <div
          class="terminal-link-hover"
          title={props.link.tip}
          style={{
            left: `${box.left}px`,
            top: `${box.top}px`,
            width: `${box.width}px`,
            height: `${box.height}px`,
          }}
        />
      )}
    </For>
  );
}

/**
 * A stopped session shows the session actions instead of a dead screen. The catalog replaces
 * the session about once a second, so the buttons are kept by command: a rebuilt one would
 * lose the click or the focus it holds.
 */
export function StoppedPanel(props: { session: SessionView }) {
  const app = useApp();
  return (
    <div class="terminal-stopped" role="group" aria-label={`${props.session.name} is stopped`}>
      <p>{props.session.host ? "Shell is stopped" : "Agent is stopped"}</p>
      <div class="terminal-actions">
        <For each={sessionCommands(app, props.session)} keyed={(command) => command.id}>
          {(command) => (
            <button
              type="button"
              class={["terminal-action", { danger: command().danger }]}
              disabled={command().disabled}
              title={command().description}
              onPointerDown={(event) => event.stopPropagation()}
              onClick={() => command().run()}
            >
              <span>{command().label}</span>
              <kbd>{command().key === "Delete" ? "Del" : command().key?.toUpperCase()}</kbd>
            </button>
          )}
        </For>
      </div>
    </div>
  );
}

/** Shown while the pane is scrolled back: how far, a way back to live, and a scrollbar. */
export function HistoryControls(props: {
  scrolled: number;
  position: () => number;
  max: () => number;
  rows: () => number;
  backToLive: () => void;
  scrollTo: (position: number) => void;
}) {
  return (
    <>
      <button class="terminal-badge" type="button" title="Back to the live view" onClick={() => props.backToLive()}>
        history −{props.scrolled}
      </button>
      <HistoryBar position={props.position} max={props.max} rows={props.rows} scrollTo={props.scrollTo} />
    </>
  );
}

/** Touch actions above the finger, which would hide them, and inside the pane. */
export function TouchBar(props: {
  bubble: TouchBubble;
  host: HTMLElement;
  select: () => void;
  copy: () => void;
  menu: () => void;
}) {
  const place = () => {
    const box = props.host.getBoundingClientRect();
    const x = props.bubble.clientX - box.left;
    const y = props.bubble.clientY - box.top;
    return { left: `${Math.max(4, Math.min(box.width - 100, x - 48))}px`, top: `${y > 64 ? y - 60 : y + 24}px` };
  };
  const act = (run: () => void) => (event: MouseEvent) => {
    event.preventDefault();
    run();
  };
  return (
    <div
      class="terminal-bubble"
      role="toolbar"
      aria-label="Touch actions"
      style={place()}
      onPointerDown={(event) => event.stopPropagation()}
      onContextMenu={(event) => event.preventDefault()}
      // A pressed button would take focus from the input and drop the soft keyboard.
      onMouseDown={(event) => event.preventDefault()}
    >
      <Show
        when={props.bubble.kind === "hold"}
        fallback={
          <button type="button" title="Copy" aria-label="Copy" onClick={act(props.copy)}>
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <rect x="8" y="8" width="12" height="12" rx="2" />
              <path d="M16 8V5a1 1 0 0 0-1-1H5a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h3" />
            </svg>
          </button>
        }
      >
        <button type="button" title="Select" aria-label="Select" onClick={act(props.select)}>
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M9 4h6M9 20h6M12 4v16M5 9v6M19 9v6" />
          </svg>
        </button>
      </Show>
      <button type="button" title="Menu" aria-label="Menu" onClick={act(props.menu)}>
        <svg viewBox="0 0 24 24" aria-hidden="true">
          <circle cx="5" cy="12" r="1.5" />
          <circle cx="12" cy="12" r="1.5" />
          <circle cx="19" cy="12" r="1.5" />
        </svg>
      </button>
    </div>
  );
}
