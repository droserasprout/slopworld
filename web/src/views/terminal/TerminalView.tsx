//! Terminal pane lifetime, canvas geometry and text input.

import { createEffect, createSignal, For, onSettled, Show, untrack } from "solid-js";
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
import {
  browserFontFallbacks,
  systemFontFallbacks,
  terminalFontPreference,
  terminalFontSpec,
  watchPixelRatio,
} from "../../platform/fonts";
import { terminalTitle } from "../../terminal/commands";
import type { Frame } from "../../terminal/frames";
import { mapKey } from "../../terminal/keys";
import { terminalLatency } from "../../terminal/latency";
import { type LinkSpan, openUrl } from "../../terminal/links";
import { PendingScroll, TerminalWheel } from "../../terminal/mouse";
import { TerminalRenderer } from "../../terminal/renderer";
import { defaultTheme, tint } from "../../terminal/theme";
import { useValue } from "../../ui/reactive";
import { bounded, terminalPalette } from "../../ui/themes/themes";
import { runSessionKey, sessionCommands } from "../agents/sessionActions";
import type { ViewDefinition, ViewProps } from "../registry";
import { HistoryBar } from "./HistoryBar";
import { openPathMenu } from "./pathMenu";
import { TerminalPointer, type TouchBubble } from "./pointer";
import { terminalMenuItems } from "./terminalMenu";
import "./terminal.css";

export const terminalView: ViewDefinition = {
  id: "terminal",
  icon: "terminal",
  title: (props) => (props.reader && props.label ? props.label : terminalTitle(props.session || "terminal")),
  component: (props) => <TerminalView {...props} />,
};

type Paste = string | Uint8Array;

function TerminalView(props: ViewProps) {
  const app = useApp();
  const name = () => props.pane.props.session ?? "";
  const platform = app.hub.transport.kind;
  const session = () => app.hub.sessions.get().find((session) => session.name === name());
  const preferences = app.services.preferences;
  const shared = () => preferences.layers.get().shared;
  const wheel = new TerminalWheel();
  const pendingScroll = new PendingScroll();
  let scrollFrame = 0;
  const pasteQueue = new PasteQueue();
  let host!: HTMLDivElement;
  let canvas!: HTMLCanvasElement;
  let input!: HTMLTextAreaElement;
  let renderer: TerminalRenderer | null = null;
  let feed: TerminalFeed | null = null;
  let showFeed: ((shown: boolean) => void) | null = null;
  let scheduled = 0;
  let blinkTimer = 0;
  let blinkOn = true;
  let composing = false;
  let compositionCommit: string | undefined;
  let selectionColor = "";
  let focusRevision = 0;
  let compositionTimer = 0;

  // A stopped session shows the session actions instead of a dead screen.
  const sessionList = useValue(app.hub.sessions);
  const stopped = () => {
    const current = sessionList().find((item) => item.name === name());
    return current && !current.runtime?.alive ? current : undefined;
  };

  const [scrolled, setScrolled] = createSignal(0);
  const [position, setPosition] = createSignal(0);
  const [waiting, setWaiting] = createSignal(true);
  const [feedback, setFeedback] = createSignal("");
  // Keystrokes the hub could not send while the daemon was away (`DroppedKeys`).
  const [dropped, setDropped] = createSignal(0);
  const status = useValue(app.hub.status);
  const [hoverLink, setHoverLink] = createSignal<{
    href: string;
    boxes: { left: number; top: number; width: number; height: number }[];
  } | null>(null);
  // A reopened terminal shows its last screen until the daemon sends a new one.
  const shown = (): Frame | null => feed?.history.get() ?? feed?.live.get() ?? app.hub.lastFrame(name()) ?? null;
  const autoResumePending = () => !!session()?.runtime?.autoResumePending;

  function paint() {
    scheduled = 0;
    if (!renderer || !props.visible()) return;
    const frame = shown();
    if (!frame) {
      renderer.clear();
      return;
    }
    const focused = document.activeElement === input;
    const shape = shared().terminalCursor;
    const cursorShape = shape === "block" ? 0 : shape === "underline" ? 1 : shape === "beam" ? 2 : frame.cursorShape;
    renderer.paint(
      cursorShape === frame.cursorShape ? frame : { ...frame, cursorShape },
      frame === feed?.live.get() && (blinkOn || !focused || !frame.cursorBlink),
      (row) => pointer.range(row),
      selectionColor,
    );
    if (frame === feed?.live.get()) terminalLatency.paint(frame);
    if (focused && frame.cursorBlink && !blinkTimer && !frame.off) {
      blinkTimer = window.setTimeout(() => {
        blinkTimer = 0;
        blinkOn = !blinkOn;
        schedule();
      }, 500);
    }
  }

  function schedule() {
    if (!scheduled) scheduled = requestAnimationFrame(paint);
  }

  function resetBlink() {
    window.clearTimeout(blinkTimer);
    blinkTimer = 0;
    blinkOn = true;
    schedule();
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

  function resetInput() {
    input.value = "";
  }

  function sendText() {
    const text = compositionCommit ?? input.value;
    compositionCommit = undefined;
    resetInput();
    if (text) sendKeys([text], true);
  }

  function sendKeys(keys: string[], literal = false) {
    pointer.clear();
    resetBlink();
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
    if (!composing) sendText();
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
        resetBlink();
        if (typeof paste === "string") target.paste(paste);
        else target.pasteImage(paste);
      },
      (error) => setFeedback(error instanceof PasteRefused ? error.message : "Clipboard read failed"),
    );
  }

  const [bubble, setBubble] = createSignal<TouchBubble | null>(null);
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
    sendText: () => {
      if (!composing) sendText();
    },
    paste: (selection: ClipboardSelection) => deliverPaste(readSystemPaste(selection)),
    copy: (text, selection) => {
      setFeedback("");
      void writeClipboard(platform, selection, text).catch(() => setFeedback("Clipboard write failed"));
    },
    openUrl: (href) => void openUrl(platform, href).catch(() => setFeedback("Could not open terminal link")),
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
        openUrl: (href) => void openUrl(platform, href).catch(() => setFeedback("Could not open terminal link")),
        copyText: (text) =>
          void writeClipboard(platform, "clipboard", text).catch(() => setFeedback("Clipboard write failed")),
        paste: () => deliverPaste(readSystemPaste("clipboard")),
        backToLive: () => {
          pendingScroll.stop();
          feed?.followLive();
          pointer.clear();
        },
      }),
  });

  /** Link spans in pane coordinates, drawn over the canvas (`DrawHover`). */
  function hoverBoxes(spans: readonly LinkSpan[]) {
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
    scrollFrame = 0;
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
      if (!scrollFrame) scrollFrame = requestAnimationFrame(applyScroll);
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
    let fontRevision = 0;
    let families: readonly string[] = [];
    const measureFont = () => {
      if (!renderer) return;
      const preference = terminalFontPreference.get();
      const font = terminalFontSpec(preference, families, platform);
      const { device } = preferences.layers.get();
      renderer.setFont({
        ...font,
        lineHeight: bounded(device.terminalLineHeight, 1, 2, 1.1),
        ligatures: device.terminalLigatures !== false,
      });
      fit();
      schedule();
    };
    const resolveFont = () => {
      const revision = ++fontRevision;
      const generation = app.hub.generation;
      const { family } = terminalFontPreference.get();
      families = [];
      measureFont();
      const loading =
        platform === "browser"
          ? app.hub.connected
            ? browserFontFallbacks(family, generation)
            : Promise.resolve([])
          : systemFontFallbacks(platform, family);
      void loading.then((resolved) => {
        if (revision !== fontRevision || (platform === "browser" && generation !== app.hub.generation)) return;
        families = resolved;
        measureFont();
      });
    };
    const updateTheme = () => {
      const palette = terminalPalette(shared(), document.documentElement.dataset.appearance === "light");
      // Theme selections are opaque colours meant as a tint (`HexColor.Hex(selection, 0.35f)`).
      selectionColor = palette.selection
        ? tint(palette.selection, 0.35)
        : getComputedStyle(host).getPropertyValue("--selection").trim();
      renderer?.setTheme(palette.theme);
      renderer?.invalidate();
      canvas.style.backgroundColor = "rgb(" + palette.theme.bg.join(" ") + ")";
      host.style.setProperty("--terminal-background", canvas.style.backgroundColor);
      schedule();
    };
    // A sidebar width drag resizes the pane on every pointer move; fit once when it ends.
    const observer = new ResizeObserver(() => {
      if (!app.workspace.layoutDragging.get()) fit();
    });
    const offDrag = app.workspace.layoutDragging.subscribe((dragging) => {
      if (!dragging) fit();
    });
    observer.observe(host);
    const themeObserver = new MutationObserver(updateTheme);
    themeObserver.observe(document.documentElement, { attributes: true });
    let lineHeight = preferences.layers.get().device.terminalLineHeight;
    let ligatures = preferences.layers.get().device.terminalLigatures;
    const offPreferences = preferences.layers.subscribe(({ device }) => {
      if (lineHeight !== device.terminalLineHeight || ligatures !== device.terminalLigatures) {
        lineHeight = device.terminalLineHeight;
        ligatures = device.terminalLigatures;
        measureFont();
      }
      updateTheme();
    });
    const offFont = terminalFontPreference.subscribe(resolveFont);
    const offReconnect = platform === "browser" ? app.hub.onConnected(resolveFont) : () => {};
    const offCaps = app.hub.capabilities.subscribe(fit);
    const offDpr = watchPixelRatio(measureFont);
    const offFocus = app.workspace.focusRequest.subscribe(() => {
      if (props.focused() && props.visible()) takeInput();
    });
    document.fonts.addEventListener("loadingdone", measureFont);
    // The Prompts submenu lists Library prompts.
    const offLibrary = app.services.library.items.retain();
    host.addEventListener("wheel", onWheel, { passive: false });
    updateTheme();
    resolveFont();
    if (props.focused() && props.visible()) takeInput();
    return () => {
      fontRevision++;
      window.clearTimeout(compositionTimer);
      offFocus();
      offDrag();
      offDpr();
      offFont();
      offPreferences();
      offReconnect();
      offCaps();
      observer.disconnect();
      themeObserver.disconnect();
      document.fonts.removeEventListener("loadingdone", measureFont);
      host.removeEventListener("wheel", onWheel);
      if (scheduled) cancelAnimationFrame(scheduled);
      if (scrollFrame) cancelAnimationFrame(scrollFrame);
      offLibrary();
      window.clearTimeout(blinkTimer);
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
      if (!previous || frame?.cx !== previous.cx || frame.cy !== previous.cy) resetBlink();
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
      window.clearTimeout(compositionTimer);
      compositionCommit = undefined;
      composing = false;
      resetInput();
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
        window.clearTimeout(blinkTimer);
        blinkTimer = 0;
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
    if (!feed || event.isComposing || composing || event.keyCode === 229 || event.getModifierState("AltGraph")) return;
    if (compositionCommit !== undefined) sendText();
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
        if (!event.repeat) deliverPaste(readSystemPaste("clipboard"));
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
      // A page jump is not a gesture: no easing (`SmoothScroll.JumpTo`).
      feed.scrollTo(Math.round(feed.position) + Math.max(1, live?.rows ?? 1) * (event.key === "PageUp" ? 1 : -1));
      return;
    }
    const key = mapKey(event, live?.altScreen ?? false);
    if (key === null) return;
    event.preventDefault();
    sendKeys([key]);
  }

  function onInput(event: InputEvent) {
    if (autoResumePending()) {
      resetInput();
      return;
    }
    if (composing || event.isComposing) return;
    sendText();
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
        <Show when={hoverLink()}>
          {(link) => (
            <For each={link().boxes}>
              {(box) => (
                <div
                  class="terminal-link-hover"
                  title={`${link().href}\n\nCtrl+click to open it on the host`}
                  style={{
                    left: `${box.left}px`,
                    top: `${box.top}px`,
                    width: `${box.width}px`,
                    height: `${box.height}px`,
                  }}
                />
              )}
            </For>
          )}
        </Show>
        <Show when={stopped()} keyed>
          {(down) => (
            <div class="terminal-stopped" role="group" aria-label={`${down.name} is stopped`}>
              <p>{down.host ? "Shell is stopped" : "Agent is stopped"}</p>
              <div class="terminal-actions">
                {sessionCommands(app, down).map((command) => (
                  <button
                    type="button"
                    class={["terminal-action", { danger: command.danger }]}
                    disabled={command.disabled}
                    title={command.description}
                    onPointerDown={(event) => event.stopPropagation()}
                    onClick={() => command.run()}
                  >
                    <span>{command.label}</span>
                    <kbd>{command.key === "Delete" ? "Del" : command.key?.toUpperCase()}</kbd>
                  </button>
                ))}
              </div>
            </div>
          )}
        </Show>
        <Show when={scrolled() > 0}>
          <button
            class="terminal-badge"
            type="button"
            title="Back to the live view"
            onClick={() => {
              pendingScroll.stop();
              feed?.followLive();
              pointer.clear();
            }}
          >
            history −{scrolled()}
          </button>
          <HistoryBar
            position={position}
            max={() => feed?.historyMax ?? 0}
            rows={() => feed?.live.get()?.rows ?? 1}
            scrollTo={(next) => {
              pendingScroll.stop();
              feed?.scrollTo(next);
            }}
          />
        </Show>
        <Show when={bubble()} keyed>
          {(shown) => {
            const box = host.getBoundingClientRect();
            // Above the finger, which would hide it, and inside the pane.
            const left = Math.max(4, Math.min(box.width - 100, shown.clientX - box.left - 48));
            const top = shown.clientY - box.top > 64 ? shown.clientY - box.top - 60 : shown.clientY - box.top + 24;
            const act = (run: () => void) => (event: MouseEvent) => {
              event.preventDefault();
              run();
            };
            return (
              <div
                class="terminal-bubble"
                role="toolbar"
                aria-label="Touch actions"
                style={{ left: `${left}px`, top: `${top}px` }}
                onPointerDown={(event) => event.stopPropagation()}
                onContextMenu={(event) => event.preventDefault()}
                // A pressed button would take focus from the input and drop the soft keyboard.
                onMouseDown={(event) => event.preventDefault()}
              >
                {shown.kind === "hold" ? (
                  <button type="button" title="Select" aria-label="Select" onClick={act(() => pointer.touchSelect())}>
                    <svg viewBox="0 0 24 24" aria-hidden="true">
                      <path d="M9 4h6M9 20h6M12 4v16M5 9v6M19 9v6" />
                    </svg>
                  </button>
                ) : (
                  <button type="button" title="Copy" aria-label="Copy" onClick={act(() => pointer.touchCopy())}>
                    <svg viewBox="0 0 24 24" aria-hidden="true">
                      <rect x="8" y="8" width="12" height="12" rx="2" />
                      <path d="M16 8V5a1 1 0 0 0-1-1H5a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h3" />
                    </svg>
                  </button>
                )}
                <button type="button" title="Menu" aria-label="Menu" onClick={act(() => pointer.touchMenu())}>
                  <svg viewBox="0 0 24 24" aria-hidden="true">
                    <circle cx="5" cy="12" r="1.5" />
                    <circle cx="12" cy="12" r="1.5" />
                    <circle cx="19" cy="12" r="1.5" />
                  </svg>
                </button>
              </div>
            );
          }}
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
          onCompositionStart={() => {
            if (compositionCommit !== undefined) sendText();
            composing = true;
          }}
          onCompositionEnd={(event) => {
            if (!composing) return;
            composing = false;
            compositionCommit = event.data;
            // Some engines dispatch a final input after compositionend. That
            // input or this fallback drains the commit, whichever comes first.
            window.clearTimeout(compositionTimer);
            compositionTimer = window.setTimeout(() => {
              if (compositionCommit !== undefined) sendText();
            }, 0);
          }}
          onFocus={() => {
            if (!input.value) resetInput();
            resetBlink();
          }}
          onBlur={() => {
            focusRevision++;
            pasteQueue.reset();
            if (!composing) sendText();
            else resetInput();
            composing = false;
            pointer.cancel();
            resetBlink();
          }}
        />
      </div>
    </section>
  );
}
