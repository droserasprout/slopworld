//! Terminal pane lifetime, canvas geometry and text input.

import { createEffect, createSignal, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { TerminalFeed } from "../../hub/terminal";
import { PasteQueue, readClipboard, readClipboardPng, writeClipboard, type ClipboardSelection } from "../../platform/clipboard";
import { browserFontFallbacks, systemFontFallbacks, terminalFontPreference, terminalFontSpec, watchPixelRatio } from "../../platform/fonts";
import { terminalTitle } from "../../terminal/commands";
import type { Frame } from "../../terminal/frames";
import { mapKey } from "../../terminal/keys";
import { terminalLatency } from "../../terminal/latency";
import { TerminalWheel } from "../../terminal/mouse";
import { TerminalRenderer } from "../../terminal/renderer";
import { defaultTheme } from "../../terminal/theme";
import { bounded, terminalPalette } from "../../ui/themes/themes";
import { useValue } from "../../ui/reactive";
import { runSessionKey, sessionCommands } from "../agents/sessionActions";
import type { ViewDefinition, ViewProps } from "../registry";
import { TerminalPointer } from "./pointer";
import "./terminal.css";

export const terminalView: ViewDefinition = {
  id: "terminal",
  icon: "❯",
  title: (props) => terminalTitle(props.session || "terminal"),
  component: (props) => <TerminalView {...props} />,
};

const MAX_IMAGE_BYTES = 20 * 1024 * 1024;
type Paste = string | Uint8Array;

function TerminalView(props: ViewProps) {
  const app = useApp();
  const name = () => props.pane.props.session ?? "";
  const platform = app.hub.transport.kind;
  const session = () => app.hub.sessions.get().find((session) => session.name === name());
  const preferences = app.services.preferences;
  const shared = () => preferences.layers.get().shared;
  const historyLimit = () => Math.floor(bounded(shared().scrollback, 0, 100_000, 0));
  const wheel = new TerminalWheel();
  const pasteQueue = new PasteQueue();
  let host!: HTMLDivElement;
  let canvas!: HTMLCanvasElement;
  let input!: HTMLTextAreaElement;
  let renderer: TerminalRenderer | null = null;
  let feed: TerminalFeed | null = null;
  let scheduled = 0;
  let blinkTimer = 0;
  let blinkOn = true;
  let composing = false;
  let compositionCommit: string | undefined;
  let selectionColor = "";
  let focusRevision = 0;
  let compositionTimer = 0;

  // A stopped session shows the mod's session actions instead of a dead screen.
  const sessionList = useValue(app.hub.sessions);
  const stopped = () => {
    const current = sessionList().find((item) => item.name === name());
    return current && !current.runtime?.alive ? current : undefined;
  };

  const [scrolled, setScrolled] = createSignal(0);
  const [waiting, setWaiting] = createSignal(true);
  const [feedback, setFeedback] = createSignal("");
  const [pastePrompt, setPastePrompt] = createSignal("");
  let confirmPaste: ((accepted: boolean) => void) | undefined;
  function settlePaste(accepted: boolean) {
    confirmPaste?.(accepted);
    confirmPaste = undefined;
    setPastePrompt("");
  }

  const shown = (): Frame | null => feed?.history.get() ?? feed?.live.get() ?? null;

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
    pasteQueue.perform(() => {
      if (feed === target && generation === app.hub.generation && run === target.runId) target.keys(keys, literal);
    });
  }

  function restoreFocus() {
    if (props.visible()) {
      app.workspace.focus(props.pane.id);
      input.focus({ preventScroll: true });
    }
  }

  function acceptsImage(): boolean {
    const info = session();
    const agent = (info?.launch?.agent || info?.launch?.commandPreset)?.split("/")[0];
    return !!info && !info.host && (agent === "codex" || agent === "claude");
  }

  async function readSystemPaste(selection: ClipboardSelection): Promise<Paste> {
    const allowImage = selection === "clipboard" && acceptsImage();
    const text = await readClipboard(platform, selection);
    if (text || !allowImage) return text;
    const image = await readClipboardPng(platform);
    if (!image) return "";
    const size = image instanceof Blob ? image.size : image.byteLength;
    if (size > MAX_IMAGE_BYTES) throw new Error("Clipboard PNG exceeds 20 MiB");
    return new Uint8Array(image instanceof Blob ? await image.arrayBuffer() : image);
  }

  function deliverPaste(value: Promise<Paste>) {
    if (!composing) sendText();
    const target = feed;
    if (!target) return;
    const generation = app.hub.generation;
    const revision = target.reset.get();
    const focus = focusRevision;
    const run = target.runId;
    const current = () => feed === target && target.reset.get() === revision && target.runId === run &&
      generation === app.hub.generation && app.hub.connected &&
      focus === focusRevision && app.workspace.focused.get() === props.pane.id;
    pasteQueue.submit(
      value,
      current,
      async (paste) => {
        setFeedback("");
        if (!paste.length) return;
        if (shared().confirmPaste === true && (typeof paste !== "string" || /[\r\n]/.test(paste))) {
          setPastePrompt(typeof paste === "string" ? "Paste multiple lines into this terminal?" : "Paste an image into this terminal?");
          const accepted = await new Promise<boolean>((resolve) => { confirmPaste = resolve; });
          if (!accepted || !current()) return;
        }
        pointer.clear();
        resetBlink();
        if (typeof paste === "string") target.paste(paste);
        else target.pasteImage(paste);
      },
      () => setFeedback("Clipboard read failed"),
    );
  }

  const pointer = new TerminalPointer({
    host: () => host,
    canvas: () => canvas,
    renderer: () => renderer,
    feed: () => feed,
    shown,
    schedule,
    focus: restoreFocus,
    platform,
    sendText: () => { if (!composing) sendText(); },
    paste: (selection: ClipboardSelection) => deliverPaste(readSystemPaste(selection)),
    copy: (text, selection) => {
      setFeedback("");
      void writeClipboard(platform, selection, text).catch(() => setFeedback("Clipboard write failed"));
    },
    copyOnSelect: () => shared().copyOnSelect === true,
    linkFailed: () => setFeedback("Could not open terminal link"),
  });

  const onWheel = (event: WheelEvent) => {
    const frame = feed?.live.get();
    const metrics = renderer?.metrics;
    if (!feed || !frame || !metrics) return;
    event.preventDefault();
    const action = wheel.route(event, frame, !!feed.historyOff, metrics.height, frame.rows);
    if (!action) return;
    if (action.kind === "history") {
      feed.scrollBy(action.lines);
    } else if (action.kind === "keys") {
      sendKeys(Array<string>(action.count).fill(action.key));
    } else {
      const cell = pointer.cellAt(event, frame);
      pointer.clear();
      feed.mouse(action.action, cell.col, cell.row, 0, action.count);
    }
  };

  onSettled(() => {
    renderer = new TerminalRenderer(canvas, defaultTheme, terminalFontSpec(terminalFontPreference.get()));
    let fontRevision = 0;
    let families: readonly string[] = [];
    const measureFont = () => {
      if (!renderer) return;
      const preference = terminalFontPreference.get();
      const font = terminalFontSpec(preference, families, platform);
      renderer.setFont({ ...font, lineHeight: bounded(preferences.layers.get().device.terminalLineHeight, 1, 2, 1.1) });
      fit();
      schedule();
    };
    const resolveFont = () => {
      const revision = ++fontRevision;
      const generation = app.hub.generation;
      const { family } = terminalFontPreference.get();
      families = [];
      measureFont();
      const loading = platform === "browser"
        ? (app.hub.connected ? browserFontFallbacks(family, generation) : Promise.resolve([]))
        : systemFontFallbacks(platform, family);
      void loading.then((resolved) => {
        if (revision !== fontRevision || (platform === "browser" && generation !== app.hub.generation)) return;
        families = resolved;
        measureFont();
      });
    };
    const updateTheme = () => {
      const palette = terminalPalette(shared(), document.documentElement.dataset.appearance === "light");
      selectionColor = palette.selection ?? getComputedStyle(host).getPropertyValue("--selection").trim();
      renderer?.setTheme(palette.theme);
      renderer?.invalidate();
      canvas.style.backgroundColor = "rgb(" + palette.theme.bg.join(" ") + ")";
      host.style.setProperty("--terminal-background", canvas.style.backgroundColor);
      schedule();
    };
    const observer = new ResizeObserver(fit);
    observer.observe(host);
    const themeObserver = new MutationObserver(updateTheme);
    themeObserver.observe(document.documentElement, { attributes: true });
    let lineHeight = preferences.layers.get().device.terminalLineHeight;
    const offPreferences = preferences.layers.subscribe(({ device }) => {
      feed?.setClientScrollbackLimit(historyLimit());
      if (lineHeight !== device.terminalLineHeight) {
        lineHeight = device.terminalLineHeight;
        measureFont();
      }
      updateTheme();
    });
    const offFont = terminalFontPreference.subscribe(resolveFont);
    const offReconnect = platform === "browser" ? app.hub.onConnected(resolveFont) : () => {};
    const offCaps = app.hub.capabilities.subscribe(fit);
    const offDpr = watchPixelRatio(measureFont);
    const offFocus = app.workspace.focusRequest.subscribe(() => {
      if (props.focused() && props.visible()) input.focus({ preventScroll: true });
    });
    document.fonts.addEventListener("loadingdone", measureFont);
    host.addEventListener("wheel", onWheel, { passive: false });
    updateTheme();
    resolveFont();
    if (props.focused() && props.visible()) input.focus({ preventScroll: true });
    return () => {
      fontRevision++;
      window.clearTimeout(compositionTimer);
      offFocus();
      offDpr();
      offFont();
      offPreferences();
      settlePaste(false);
      offReconnect();
      offCaps();
      observer.disconnect();
      themeObserver.disconnect();
      document.fonts.removeEventListener("loadingdone", measureFont);
      host.removeEventListener("wheel", onWheel);
      if (scheduled) cancelAnimationFrame(scheduled);
      window.clearTimeout(blinkTimer);
      pointer.cancel();
      renderer = null;
    };
  });

  createEffect(
    name,
    (name) => {
      if (!name) return;
      const handle = app.hub.openTerminal(name);
      const target = handle.feed;
      feed = target;
      target.setClientScrollbackLimit(historyLimit());
      const update = () => {
        setScrolled(target.history.get()?.off ?? 0);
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
        update();
      });
      const offReset = target.reset.subscribe(() => {
        pointer.cancel(false);
        pointer.clear();
        settlePaste(false);
        pasteQueue.reset();
        window.clearTimeout(compositionTimer);
        compositionCommit = undefined;
        composing = false;
        resetInput();
        update();
      });
      renderer?.invalidate();
      fit();
      update();
      return () => {
        pointer.cancel();
        pointer.clear();
        pasteQueue.reset();
        offLive();
        offHistory();
        offReset();
        handle.release();
        feed = null;
      };
    },
  );

  createEffect(
    () => ({ focused: props.focused(), visible: props.visible() }),
    ({ focused, visible }) => {
      if (!focused || !visible) settlePaste(false);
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
        if (focused && props.focused()) input.focus({ preventScroll: true });
      });
    },
  );

  function onKeyDown(event: KeyboardEvent) {
    const down = stopped();
    if (down) {
      if (!event.ctrlKey && !event.altKey && !event.metaKey && runSessionKey(app, down, event.key)) event.preventDefault();
      return;
    }
    if (!feed || event.isComposing || composing || event.keyCode === 229 || event.getModifierState("AltGraph")) return;
    if (confirmPaste && (event.key === "Enter" || event.key === "Escape")) {
      event.preventDefault();
      settlePaste(event.key === "Enter");
      return;
    }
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
    if (!live?.altScreen && event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey &&
        (event.key === "PageUp" || event.key === "PageDown")) {
      event.preventDefault();
      feed.scrollBy(Math.max(1, live?.rows ?? 1) * (event.key === "PageUp" ? 1 : -1));
      return;
    }
    const key = mapKey(event, live?.altScreen ?? false);
    if (key === null) return;
    event.preventDefault();
    sendKeys([key]);
  }

  function onInput(event: InputEvent) {
    if (composing || event.isComposing) return;
    sendText();
  }

  function onPaste(event: ClipboardEvent) {
    event.preventDefault();
    const data = event.clipboardData;
    const text = data?.getData("text/plain") ?? "";
    if (text) {
      deliverPaste(Promise.resolve(text));
      return;
    }
    if (!acceptsImage()) return;
    const image = [...(data?.files ?? [])].find((file) => file.type === "image/png");
    if (!image) return;
    if (image.size > MAX_IMAGE_BYTES) {
      setFeedback("Clipboard PNG exceeds 20 MiB");
      return;
    }
    deliverPaste(image.arrayBuffer().then((bytes) => new Uint8Array(bytes)));
  }

  return (
    <section class="terminal-view">
      <div ref={host} class="terminal-body"
        onPointerDown={(event) => pointer.down(event)}
        onPointerMove={(event) => pointer.move(event)}
        onPointerUp={(event) => pointer.up(event)}
        onPointerCancel={() => pointer.cancel()}
        onLostPointerCapture={() => pointer.cancel()}
        onContextMenu={(event) => pointer.menu(event)}
        onAuxClick={(event) => event.preventDefault()}>
        <canvas ref={canvas} class="terminal-canvas" />
        <Show when={waiting() && !stopped()}>
          <div class="terminal-waiting">Waiting for {name()}…</div>
        </Show>
        <Show when={stopped()} keyed>
          {(down) => (
            <div class="terminal-stopped" role="group" aria-label={`${down.name} is stopped`}>
              <p>{down.host ? "Shell is stopped" : "Agent is stopped"}</p>
              <div class="terminal-actions">
                {sessionCommands(app, down).map((command) => (
                  <button type="button" class={["terminal-action", { danger: command.danger }]}
                    disabled={command.disabled} title={command.description}
                    onPointerDown={(event) => event.stopPropagation()}
                    onClick={() => command.run()}>
                    <span>{command.label}</span>
                    <kbd>{command.key === "Delete" ? "Del" : command.key?.toUpperCase()}</kbd>
                  </button>
                ))}
              </div>
            </div>
          )}
        </Show>
        <Show when={scrolled() > 0}>
          <button class="terminal-badge" type="button" title="Scroll to bottom" onClick={() => feed?.followLive()}>
            history −{scrolled()}
          </button>
        </Show>
        <Show when={feedback()}>
          <span class="terminal-feedback" role="status">{feedback()}</span>
        </Show>
        <Show when={pastePrompt()}>
          <div class="terminal-paste-confirm" role="group" aria-label="Confirm paste">
            <span role="status">{pastePrompt()}</span>
            <button class="btn" type="button" onClick={() => { settlePaste(false); restoreFocus(); }}>Cancel</button>
            <button class="btn primary" type="button" onClick={() => { settlePaste(true); restoreFocus(); }}>Paste</button>
          </div>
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
          onBlur={(event) => {
            if (confirmPaste && event.relatedTarget instanceof HTMLElement && event.relatedTarget.closest(".terminal-paste-confirm")) return;
            settlePaste(false);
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
