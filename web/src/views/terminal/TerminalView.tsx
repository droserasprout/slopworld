//! Terminal pane lifetime, canvas geometry, painting and keyboard input. The font and
//! colours live in `appearance.ts`, the text field in `textInput.ts`, pointer input in
//! `pointer.ts` and what is drawn over the canvas in `TerminalOverlays.tsx`.

import { createEffect, createSignal, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { keystrokeCount, type TerminalFeed } from "../../hub/terminal";
import {
  acceptsImagePaste,
  type ClipboardSelection,
  choosePasteImage,
  PasteQueue,
  PasteRefused,
  readClipboard,
  readClipboardImage,
  writeClipboard,
} from "../../platform/clipboard";
import { terminalFontPreference, terminalFontSpec } from "../../platform/fonts";
import { terminalTitle } from "../../terminal/commands";
import type { Frame } from "../../terminal/frames";
import { mapKey } from "../../terminal/keys";
import { terminalLatency } from "../../terminal/latency";
import { type LinkSpan, openUrl } from "../../terminal/links";
import { PendingScroll, TerminalWheel } from "../../terminal/mouse";
import { TerminalRenderer } from "../../terminal/renderer";
import { defaultTheme } from "../../terminal/theme";
import { useValue } from "../../ui/reactive";
import { runSessionKey } from "../agents/sessionActions";
import type { ViewDefinition, ViewProps } from "../registry";
import { TerminalAppearance } from "./appearance";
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

type Paste = string | Uint8Array;

function TerminalView(props: ViewProps) {
  const app = useApp();
  const name = () => props.pane.props.session ?? "";
  const platform = app.hub.transport.kind;
  const session = () => app.hub.sessions.get().find((session) => session.name === name());
  const preferences = app.services.preferences;
  const wheel = new TerminalWheel();
  const pendingScroll = new PendingScroll();
  const pasteQueue = new PasteQueue();
  let host!: HTMLDivElement;
  let canvas!: HTMLCanvasElement;
  let input!: HTMLTextAreaElement;
  let renderer: TerminalRenderer | null = null;
  let feed: TerminalFeed | null = null;
  let showFeed: ((shown: boolean) => void) | null = null;
  /** Bumped when the input loses focus or the pane hides; a paste read before that is dropped. */
  let focusRevision = 0;
  const painter = new FrameTask(paint);
  const scroller = new FrameTask(applyScroll);
  const schedule = () => painter.request();
  const blink = new CursorBlink(schedule);
  const textInput = new TerminalTextInput(
    () => input,
    (text) => sendKeys([text], true),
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
      renderer.clear();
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

  function sendKeys(keys: string[], literal = false) {
    pointer.clear();
    blink.restart();
    const target = feed;
    if (!target) return;
    const generation = app.hub.generation;
    const run = target.runId;
    const drop = () => setDropped((count) => count + keystrokeCount(keys, literal));
    pasteQueue.perform(
      () => {
        if (feed !== target || run !== target.runId) return;
        if (generation !== app.hub.generation || !target.keys(keys, literal)) drop();
      },
      // Keys queued behind a discarded paste never reached the pane.
      drop,
    );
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

  function acceptsImage(): boolean {
    return acceptsImagePaste(session());
  }

  async function readSystemPaste(selection: ClipboardSelection): Promise<Paste> {
    const allowImage = selection === "clipboard" && acceptsImage();
    const text = await readClipboard(platform, selection);
    if (text || !allowImage) return text;
    return (await readClipboardImage(platform)) ?? "";
  }

  function deliverPaste(value: Promise<Paste>) {
    textInput.settle();
    const target = feed;
    if (!target) return;
    const generation = app.hub.generation;
    const revision = target.reset.get();
    const focus = focusRevision;
    const run = target.runId;
    const current = () =>
      feed === target &&
      target.reset.get() === revision &&
      target.runId === run &&
      generation === app.hub.generation &&
      app.hub.connected &&
      focus === focusRevision &&
      app.workspace.focused.get() === props.pane.id;
    pasteQueue.submit(
      value,
      current,
      async (paste) => {
        setFeedback("");
        if (!paste.length) return;
        pointer.clear();
        blink.restart();
        if (typeof paste === "string") target.paste(paste);
        else target.pasteImage(paste);
      },
      (error) => setFeedback(error instanceof PasteRefused ? error.message : "Clipboard read failed"),
    );
  }

  const pasteFrom = (selection: ClipboardSelection) => deliverPaste(readSystemPaste(selection));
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
    paste: pasteFrom,
    copy: copyText,
    openUrl: openLink,
    openPath: (request, x, y) => void openPathMenu(app, request, x, y),
    hover: (link) =>
      setHoverLink(
        link && document.activeElement === input ? { href: link.href, boxes: hoverBoxes(link.spans) } : null,
      ),
    menu: (parts) =>
      terminalMenuItems({
        ...parts,
        app,
        paneId: props.pane.id,
        session: name(),
        scrolled: !!feed?.historyOff,
        openUrl: openLink,
        copyText,
        paste: () => pasteFrom("clipboard"),
        backToLive,
      }),
  });

  /** Link spans in pane coordinates, drawn over the canvas. */
  function hoverBoxes(spans: readonly LinkSpan[]): HoverBox[] {
    const metrics = renderer?.metrics;
    const frame = shown();
    if (!metrics || !frame) return [];
    const lift = (frame.shift ?? 0) * metrics.height;
    return spans.map((span) => ({
      left: canvas.offsetLeft + span.start * metrics.width,
      top: canvas.offsetTop + span.row * metrics.height - lift,
      width: (span.end - span.start) * metrics.width,
      height: metrics.height,
    }));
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
      sendKeys(Array<string>(action.count).fill(action.key));
    } else {
      const cell = pointer.cellAt(position, frame);
      pointer.clear();
      feed.mouse(action.action, cell.col, cell.row, 0, action.count);
    }
  }

  onSettled(() => {
    renderer = new TerminalRenderer(canvas, defaultTheme, terminalFontSpec(terminalFontPreference.get()));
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
    const offReset = target.reset.subscribe(() => {
      pendingScroll.stop();
      pointer.cancel(false);
      pointer.clear();
      pasteQueue.reset();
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
      pasteQueue.reset();
      offLive();
      offHistory();
      offLost();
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
        focusRevision++;
        blink.stop();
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

  function onKeyDown(event: KeyboardEvent) {
    const down = stopped();
    if (down) {
      if (!event.ctrlKey && !event.altKey && !event.metaKey && runSessionKey(app, down, event.key))
        event.preventDefault();
      return;
    }
    // Keep input out of the resume picker while the daemon resumes the agent.
    // Workspace chords were already taken in the capture phase.
    if (autoResumePending()) {
      if (event.key !== "Shift" && event.key !== "Control" && event.key !== "Alt" && event.key !== "Meta")
        event.preventDefault();
      return;
    }
    if (!feed || textInput.ownsKey(event) || event.getModifierState("AltGraph")) return;
    textInput.sendCommit();
    const ctrl = event.ctrlKey && !event.altKey && !event.metaKey;
    if (ctrl && event.code === "KeyC") {
      if (pointer.copy() || event.shiftKey) {
        event.preventDefault();
        return;
      }
    }
    if (ctrl && event.code === "KeyV") {
      // Native browser paste events preserve user gesture permission and image data.
      if (platform === "tauri" || event.repeat) {
        event.preventDefault();
        if (!event.repeat) pasteFrom("clipboard");
      }
      return;
    }
    const live = feed.live.get();
    if (
      !live?.altScreen &&
      event.shiftKey &&
      !event.ctrlKey &&
      !event.altKey &&
      !event.metaKey &&
      (event.key === "PageUp" || event.key === "PageDown")
    ) {
      event.preventDefault();
      pendingScroll.stop();
      // A page jump is not a gesture: no easing.
      feed.scrollTo(Math.round(feed.position) + Math.max(1, live?.rows ?? 1) * (event.key === "PageUp" ? 1 : -1));
      return;
    }
    const key = mapKey(event, live?.altScreen ?? false);
    if (key === null) return;
    event.preventDefault();
    sendKeys([key]);
  }

  function onInput(event: InputEvent) {
    if (autoResumePending()) textInput.discard();
    else textInput.input(event);
  }

  function onPaste(event: ClipboardEvent) {
    event.preventDefault();
    if (autoResumePending()) return;
    const data = event.clipboardData;
    const text = data?.getData("text/plain") ?? "";
    if (text) {
      deliverPaste(Promise.resolve(text));
      return;
    }
    const image = choosePasteImage([...(data?.files ?? [])]);
    if (!image) return;
    if (!acceptsImage()) {
      setFeedback("Images paste only into Claude Code or Codex");
      return;
    }
    if (image instanceof PasteRefused) {
      setFeedback(image.message);
      return;
    }
    deliverPaste(image.arrayBuffer().then((bytes) => new Uint8Array(bytes)));
  }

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
          onKeyDown={onKeyDown}
          onInput={(event) => onInput(event as InputEvent)}
          onPaste={onPaste}
          onCompositionStart={() => textInput.compositionStart()}
          onCompositionEnd={(event) => textInput.compositionEnd(event.data)}
          onFocus={() => blink.restart()}
          onBlur={() => {
            focusRevision++;
            pasteQueue.reset();
            textInput.blur();
            pointer.cancel();
            blink.restart();
          }}
        />
      </div>
    </section>
  );
}
