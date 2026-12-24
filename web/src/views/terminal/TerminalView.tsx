//! Terminal pane lifetime, canvas geometry and painting. The font and colours live in
//! `appearance.ts`, the text field in `textInput.ts`, keys and pastes in `keyboard.ts`,
//! pointer input in `pointer.ts` and what is drawn over the canvas in `TerminalOverlays.tsx`.

import { createEffect, createSignal, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import type { TerminalFeed } from "../../hub/terminal";
import { type ClipboardSelection, writeClipboard } from "../../platform/clipboard";
import { terminalFontPreference, terminalFontSpec } from "../../platform/fonts";
import { terminalTitle } from "../../terminal/commands";
import type { Frame } from "../../terminal/frames";
import { terminalLatency } from "../../terminal/latency";
import { type LinkSpan, openUrl } from "../../terminal/links";
import { PendingScroll, TerminalWheel } from "../../terminal/mouse";
import { shownRowTop, TerminalRenderer } from "../../terminal/renderer";
import { defaultTheme } from "../../terminal/theme";
import { useValue } from "../../ui/reactive";
import { openCard } from "../inbox/links";
import type { ViewDefinition, ViewProps } from "../registry";
import { TerminalAppearance } from "./appearance";
import { knownCard, mayNameCard } from "./cardLinks";
import { commandFailure, TerminalKeyboard } from "./keyboard";
import { openPathMenu } from "./pathMenu";
import { TerminalPointer, type TouchBubble } from "./pointer";
import { CursorBlink, FrameTask } from "./scheduling";
import { HistoryControls, type HoverBox, type HoverLink, LinkHover, StoppedPanel, TouchBar } from "./TerminalOverlays";
import { terminalMenuItems } from "./terminalMenu";
import { TerminalTextInput } from "./textInput";
import "./terminal.css";

export const terminalView: ViewDefinition = {
  id: "terminal",
  icon: "terminal",
  title: (props) => terminalTitle(props.session || "terminal"),
  component: (props) => <TerminalView {...props} />,
};

function TerminalView(props: ViewProps) {
  const app = useApp();
  const name = () => props.pane.props.session ?? "";
  const platform = app.hub.transport.kind;
  const session = () => app.hub.sessions.get().find((session) => session.name === name());
  const preferences = app.services.preferences;
  const wheel = new TerminalWheel();
  const pendingScroll = new PendingScroll();
  let host!: HTMLDivElement;
  let canvas!: HTMLCanvasElement;
  let input!: HTMLTextAreaElement;
  let renderer: TerminalRenderer | null = null;
  let feed: TerminalFeed | null = null;
  let showFeed: ((shown: boolean) => void) | null = null;
  const painter = new FrameTask(paint);
  const scroller = new FrameTask(applyScroll);
  const schedule = () => painter.request();
  const blink = new CursorBlink(schedule);
  const textInput = new TerminalTextInput(
    () => input,
    (text) => keyboard.sendKeys([text], true),
  );
  const look = new TerminalAppearance({
    hub: app.hub,
    preferences,
    platform,
    renderer: () => renderer,
    canvas: () => canvas,
    host: () => host,
    measured: () => {
      fit();
      schedule();
    },
    repaint: schedule,
  });

  const sessionList = useValue(app.hub.sessions);
  const stopped = () => {
    const current = sessionList().find((item) => item.name === name());
    return current && !current.runtime?.alive ? current : undefined;
  };

  const [scrolled, setScrolled] = createSignal(0);
  const [position, setPosition] = createSignal(0);
  const [waiting, setWaiting] = createSignal(true);
  const [feedback, setFeedback] = createSignal("");
  // Keystrokes the hub could not send while the daemon was away.
  const [dropped, setDropped] = createSignal(0);
  const status = useValue(app.hub.status);
  const [hoverLink, setHoverLink] = createSignal<HoverLink | null>(null);
  const [bubble, setBubble] = createSignal<TouchBubble | null>(null);
  // A reopened terminal shows its last screen until the daemon sends a new one.
  const shown = (): Frame | null => feed?.history.get() ?? feed?.live.get() ?? app.hub.lastFrame(name()) ?? null;
  const autoResumePending = () => !!session()?.runtime?.autoResumePending;

  function paint() {
    if (!renderer || !props.visible()) return;
    const frame = shown();
    if (!frame) {
      renderer.release();
      return;
    }
    const focused = document.activeElement === input;
    const live = frame === feed?.live.get();
    const shape = preferences.layers.get().shared.terminalCursor;
    const cursorShape = shape === "block" ? 0 : shape === "underline" ? 1 : shape === "beam" ? 2 : frame.cursorShape;
    renderer.paint(
      cursorShape === frame.cursorShape ? frame : { ...frame, cursorShape },
      live && (blink.on || !focused || !frame.cursorBlink),
      (row) => pointer.range(row),
      look.selectionColor,
    );
    if (live) terminalLatency.paint(frame);
    if (focused && frame.cursorBlink && !frame.off) blink.arm();
  }

  function fit() {
    if (!renderer || !feed || !props.visible()) return;
    const focused = app.workspace.focusedPane();
    if (focused?.view === "terminal" && focused.props.session === name() && focused.id !== props.pane.id) return;
    const box = host.getBoundingClientRect();
    if (box.width <= 16 || box.height <= 16) return;
    const size = renderer.fit(box.width - 16, box.height - 16);
    const caps = app.hub.capabilities.get()?.terminal;
    if (caps) {
      size.cols = Math.max(caps.minCols, Math.min(caps.maxCols, size.cols));
      size.rows = Math.max(caps.minRows, Math.min(caps.maxRows, size.rows));
    }
    feed.resize(size);
  }

  /** Focus that follows the pane, not a tap on it: a quiet pick leaves the soft keyboard down. */
  function takeInput() {
    if (!app.workspace.quietFocus.get()) input.focus({ preventScroll: true });
  }

  function restoreFocus() {
    if (props.visible()) {
      app.workspace.focus(props.pane.id);
      input.focus({ preventScroll: true });
    }
  }

  const openLink = (href: string) =>
    void openUrl(platform, href).catch(() => setFeedback("Could not open terminal link"));
  const copyText = (text: string, selection: ClipboardSelection = "clipboard") => {
    setFeedback("");
    void writeClipboard(platform, selection, text).catch(() => setFeedback("Clipboard write failed"));
  };

  /** Leave history for the live screen. */
  function backToLive() {
    pendingScroll.stop();
    feed?.followLive();
    pointer.clear();
  }

  const pointer = new TerminalPointer({
    host: () => host,
    canvas: () => canvas,
    renderer: () => renderer,
    feed: () => feed,
    shown,
    schedule,
    focus: restoreFocus,
    bubble: setBubble,
    swipe: (position, deltaY) => scrollAt(position, { deltaMode: 0, deltaX: 0, deltaY }),
    platform,
    sendText: () => textInput.settle(),
    paste: (selection) => keyboard.pasteFrom(selection),
    copy: copyText,
    openUrl: openLink,
    openPath: (request, x, y) => void openPathMenu(app, request, x, y),
    mayNameCard: (key) => mayNameCard(app.services.boards.catalog.value.get(), key),
    cardTip: (key) => {
      const card = knownCard(app.services.boards.catalog.value.get(), key);
      return card && `${card.key} ${card.title}\n\nCtrl+click to open the card`;
    },
    openCard: (key) => openCard(app, key),
    hover: (link) =>
      setHoverLink(link && document.activeElement === input ? { tip: link.tip, boxes: hoverBoxes(link.spans) } : null),
    menu: (parts) =>
      terminalMenuItems({
        ...parts,
        app,
        paneId: props.pane.id,
        session: name(),
        scrolled: !!feed?.historyOff,
        openUrl: openLink,
        copyText,
        paste: () => keyboard.pasteFrom("clipboard"),
        backToLive,
      }),
  });

  const keyboard = new TerminalKeyboard({
    app,
    platform,
    textInput,
    paneId: () => props.pane.id,
    feed: () => feed,
    session,
    stopped,
    autoResumePending,
    pointer: () => pointer,
    restartBlink: () => blink.restart(),
    stopScroll: () => pendingScroll.stop(),
    feedback: setFeedback,
    dropped: (count) => setDropped((dropped) => dropped + count),
  });

  /** Link spans in pane coordinates, drawn over the canvas. */
  function hoverBoxes(spans: readonly LinkSpan[]): HoverBox[] {
    const frame = shown();
    if (!renderer || !frame) return [];
    const { metrics, dpr } = renderer;
    // Painted row edges, clipped to the canvas: the partial bottom row shows only its top.
    const rowTop = (row: number) => shownRowTop(row, frame.shift ?? 0, metrics.height, dpr);
    const height = canvas.height / dpr;
    return spans.map((span) => {
      const top = Math.max(0, rowTop(span.row));
      const bottom = Math.min(height, rowTop(span.row + 1));
      return {
        left: canvas.offsetLeft + span.start * metrics.width,
        top: canvas.offsetTop + top,
        width: (span.end - span.start) * metrics.width,
        height: bottom - top,
      };
    });
  }

  function applyScroll() {
    if (!feed || !pendingScroll.active) return;
    feed.scrollBy(pendingScroll.take());
  }

  const onWheel = (event: WheelEvent) => {
    if (!feed?.live.get() || !renderer?.metrics) return;
    event.preventDefault();
    scrollAt(event, event);
  };

  /** Route wheel travel, or a touch swipe expressed as one, at a pointer position. */
  function scrollAt(
    position: { clientX: number; clientY: number },
    delta: Pick<WheelEvent, "deltaMode" | "deltaX" | "deltaY">,
  ) {
    const frame = feed?.live.get();
    const metrics = renderer?.metrics;
    if (!feed || !frame || !metrics) return;
    const action = wheel.route(delta, frame, !!feed.historyOff, metrics.height, frame.rows);
    if (!action) return;
    if (action.kind === "history") {
      pendingScroll.add(action.lines);
      scroller.request();
    } else if (action.kind === "keys") {
      keyboard.sendKeys(Array<string>(action.count).fill(action.key));
    } else {
      const cell = pointer.cellAt(position, frame);
      pointer.clear();
      feed.mouse(action.action, cell.col, cell.row, 0, action.count);
    }
  }

  onSettled(() => {
    renderer = new TerminalRenderer(canvas, defaultTheme, terminalFontSpec(terminalFontPreference.get().size));
    // A sidebar width drag resizes the pane on every pointer move; fit once when it ends.
    const observer = new ResizeObserver(() => {
      if (!app.workspace.layoutDragging.get()) fit();
    });
    const offDrag = app.workspace.layoutDragging.subscribe((dragging) => {
      if (!dragging) fit();
    });
    observer.observe(host);
    const offCaps = app.hub.capabilities.subscribe(fit);
    const offFocus = app.workspace.focusRequest.subscribe(() => {
      if (props.focused() && props.visible()) takeInput();
    });
    // The Prompts submenu lists Library prompts.
    const offLibrary = app.services.library.items.retain();
    host.addEventListener("wheel", onWheel, { passive: false });
    const offLook = look.start();
    if (props.focused() && props.visible()) takeInput();
    return () => {
      offLook();
      textInput.dispose();
      offFocus();
      offDrag();
      offCaps();
      observer.disconnect();
      host.removeEventListener("wheel", onWheel);
      painter.cancel();
      scroller.cancel();
      offLibrary();
      blink.stop();
      pointer.cancel();
      renderer = null;
    };
  });

  createEffect(name, (name) => {
    if (!name) return;
    const handle = app.hub.openTerminal(name, untrack(props.visible));
    showFeed = handle.show;
    const target = handle.feed;
    feed = target;
    const update = () => {
      setScrolled(target.history.get()?.off ?? 0);
      setPosition(target.position);
      setWaiting(shown() === null);
      schedule();
    };
    let previous = target.live.get();
    const offLive = target.live.subscribe((frame) => {
      pointer.liveChanged(previous, frame);
      if (!previous || frame?.cx !== previous.cx || frame.cy !== previous.cy) blink.restart();
      previous = frame;
      update();
    });
    const offHistory = target.history.subscribe((frame) => {
      pointer.historyChanged(frame);
      pointer.leave();
      update();
    });
    // Input the hub held for a new socket and then lost with it.
    let lost = target.lostKeystrokes.get();
    const offLost = target.lostKeystrokes.subscribe((count) => {
      setDropped((dropped) => dropped + count - lost);
      lost = count;
    });
    // Pastes and prompt inserts have no reply; the daemon reports a failure on this socket only.
    const offFailed = app.hub.on("commandFailed", (failed) => {
      if (failed.session === name) setFeedback(commandFailure(failed));
    });
    const offReset = target.reset.subscribe(() => {
      pendingScroll.stop();
      pointer.streamReset();
      keyboard.reset();
      textInput.reset();
      update();
    });
    renderer?.invalidate();
    // Snapshot reads: the name is this effect's source, and visibility has its own effect.
    untrack(() => {
      fit();
      update();
    });
    return () => {
      pointer.cancel();
      pointer.clear();
      keyboard.reset();
      offLive();
      offHistory();
      offLost();
      offFailed();
      offReset();
      pendingScroll.stop();
      setHoverLink(null);
      handle.release();
      showFeed = null;
      feed = null;
    };
  });

  createEffect(
    () => status().kind === "connected",
    (online) => {
      if (online) setDropped(0);
    },
  );

  createEffect(
    () => ({ focused: props.focused(), visible: props.visible() }),
    ({ focused, visible }) => {
      showFeed?.(visible);
      if (!visible) {
        pointer.cancel();
        keyboard.hidden();
        blink.stop();
        // A hidden pane stays mounted: give back its canvas memory. Showing it again
        // fits and paints in full below.
        renderer?.release();
        return;
      }
      queueMicrotask(() => {
        if (!props.visible()) return;
        fit();
        schedule();
        if (focused && props.focused()) takeInput();
      });
    },
  );

  return (
    <section class="terminal-view">
      <div
        ref={host}
        class="terminal-body"
        onPointerDown={(event) => pointer.down(event)}
        onPointerMove={(event) => pointer.move(event)}
        onPointerUp={(event) => pointer.up(event)}
        onPointerCancel={() => pointer.cancel()}
        onLostPointerCapture={() => pointer.cancel()}
        onPointerLeave={() => pointer.leave()}
        onContextMenu={(event) => pointer.menu(event)}
        onAuxClick={(event) => event.preventDefault()}
      >
        <canvas ref={canvas} class="terminal-canvas" />
        <Show when={waiting() && !stopped()}>
          <div class="terminal-waiting">
            {status().kind === "connected" ? "Waiting for output" : `Daemon ${status().kind}`}
          </div>
        </Show>
        <Show when={status().kind !== "connected" && !waiting()}>
          <div class="terminal-offline" role="status">
            daemon {status().kind} - reconnecting
            {dropped() > 0 ? ` - ${dropped()} keystroke${dropped() === 1 ? "" : "s"} not delivered` : ""}
          </div>
        </Show>
        <Show when={hoverLink()}>{(link) => <LinkHover link={link()} />}</Show>
        <Show when={stopped()} keyed>
          {(down) => <StoppedPanel session={down} />}
        </Show>
        <Show when={scrolled() > 0}>
          <HistoryControls
            scrolled={scrolled()}
            position={position}
            max={() => feed?.historyMax ?? 0}
            rows={() => feed?.live.get()?.rows ?? 1}
            backToLive={backToLive}
            scrollTo={(next) => {
              pendingScroll.stop();
              feed?.scrollTo(next);
            }}
          />
        </Show>
        <Show when={bubble()} keyed>
          {(touch) => (
            <TouchBar
              bubble={touch}
              host={host}
              select={() => pointer.touchSelect()}
              copy={() => pointer.touchCopy()}
              menu={() => pointer.touchMenu()}
            />
          )}
        </Show>
        <Show when={feedback()}>
          <span class="terminal-feedback" role="status">
            {feedback()}
          </span>
        </Show>
        <textarea
          ref={input}
          class="terminal-input"
          aria-label={`Terminal input for ${name()}`}
          autocapitalize="off"
          autocomplete="off"
          autocorrect="off"
          spellcheck={false}
          onKeyDown={(event) => keyboard.keyDown(event)}
          onInput={(event) => keyboard.input(event as InputEvent)}
          onPaste={(event) => keyboard.paste(event)}
          onCompositionStart={() => textInput.compositionStart()}
          onCompositionEnd={(event) => textInput.compositionEnd(event.data)}
          onFocus={() => blink.restart()}
          onBlur={() => {
            keyboard.blur();
            textInput.blur();
            pointer.cancel();
            blink.restart();
          }}
        />
      </div>
    </section>
  );
}
