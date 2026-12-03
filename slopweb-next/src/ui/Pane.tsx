//! One terminal pane: subscription, painting, sizing and input for a session.
//!
//! The canvas and painter are imperative; Solid only owns the pane's lifetime and
//! the small amount of chrome around it.

import { createEffect, createSignal, onSettled, Show } from "solid-js";
import type { Hub } from "../hub/hub";
import type { TerminalFeed } from "../hub/terminal";
import type { Frame } from "../terminal/frames";
import { mapKey } from "../terminal/keys";
import { TerminalRenderer, type FontSpec } from "../terminal/renderer";
import { defaultTheme } from "../terminal/theme";

const FONT: FontSpec = {
  family: '"JetBrainsMono Nerd Font Mono", "JetBrains Mono", "DejaVu Sans Mono", "Noto Sans Mono", monospace',
  size: 14,
};
const WHEEL_LINES = 3;

export function Pane(props: { hub: Hub; name: string }) {
  let host!: HTMLDivElement;
  let canvas!: HTMLCanvasElement;
  let input!: HTMLTextAreaElement;
  let renderer: TerminalRenderer | null = null;
  let feed: TerminalFeed | null = null;
  let scheduled = 0;
  let composing = false;

  const [title, setTitle] = createSignal("");
  const [scrolled, setScrolled] = createSignal(0);
  const [focused, setFocused] = createSignal(false);
  const [waiting, setWaiting] = createSignal(true);

  const shown = (): Frame | null => feed?.history.get() ?? feed?.live.get() ?? null;

  const paint = () => {
    scheduled = 0;
    const frame = shown();
    if (!renderer || !frame) return;
    renderer.paint(frame, true);
  };
  const schedule = () => {
    if (!scheduled) scheduled = requestAnimationFrame(paint);
  };

  const fit = () => {
    if (!renderer || !feed) return;
    const box = host.getBoundingClientRect();
    feed.resize(renderer.fit(box.width - 16, box.height - 16));
  };

  // Component-level setup: painter, sizing, fonts.
  onSettled(() => {
    renderer = new TerminalRenderer(canvas, defaultTheme, FONT);
    const observer = new ResizeObserver(() => fit());
    observer.observe(host);
    void document.fonts.ready.then(() => {
      renderer?.setFont(FONT);
      fit();
      schedule();
    });
    input.focus();
    return () => {
      observer.disconnect();
      if (scheduled) cancelAnimationFrame(scheduled);
      renderer = null;
    };
  });

  // Subscription follows the session name.
  createEffect(
    () => props.name,
    (name) => {
      const handle = props.hub.openTerminal(name);
      feed = handle.feed;
      setWaiting(feed.live.get() === null);
      renderer?.invalidate();
      const update = () => {
        const frame = shown();
        setTitle(frame?.title ?? "");
        setScrolled(feed?.historyOff ?? 0);
        setWaiting(frame === null);
        schedule();
      };
      const offLive = feed.live.subscribe(update);
      const offHistory = feed.history.subscribe(() => {
        renderer?.invalidate();
        update();
      });
      fit();
      update();
      return () => {
        offLive();
        offHistory();
        handle.release();
        feed = null;
      };
    },
  );

  // ---- input -----------------------------------------------------------------

  const onKeyDown = (e: KeyboardEvent) => {
    if (!feed || e.isComposing || composing) return;
    const key = mapKey(e, feed.live.get()?.altScreen ?? false);
    if (key === null) return;
    e.preventDefault();
    feed.keys([key], false);
  };

  const sendText = () => {
    const text = input.value;
    input.value = "";
    if (text && feed) feed.keys([text], true);
  };

  const onInput = (e: InputEvent) => {
    if (composing || e.isComposing) return;
    sendText();
  };

  const onPaste = (e: ClipboardEvent) => {
    e.preventDefault();
    feed?.paste(e.clipboardData?.getData("text/plain") ?? "");
  };

  const onWheel = (e: WheelEvent) => {
    if (!feed) return;
    e.preventDefault();
    const lines = Math.sign(e.deltaY) * WHEEL_LINES;
    feed.scrollBy(-lines);
  };

  return (
    <section class={["pane", { focused: focused() }]}>
      <header class="pane-header">
        <span class="pane-name">{props.name}</span>
        <span class="pane-title">{title()}</span>
        <Show when={scrolled() > 0}>
          <span class="pane-badge">history −{scrolled()}</span>
        </Show>
      </header>
      <div
        class="pane-body"
        ref={[(el) => (host = el), (el) => el.addEventListener("wheel", onWheel, { passive: false })]}
        onMouseDown={(e) => {
          // Keep focus in the input element; the canvas is not a focus target.
          e.preventDefault();
          input.focus();
        }}>
        <canvas ref={canvas} class="pane-canvas" />
        <Show when={waiting()}>
          <div class="pane-waiting">Waiting for {props.name}…</div>
        </Show>
        <textarea
          ref={input}
          class="pane-input"
          aria-label={`Terminal input for ${props.name}`}
          autocapitalize="off"
          autocomplete="off"
          spellcheck={false}
          onKeyDown={onKeyDown}
          onInput={onInput}
          onPaste={onPaste}
          onCompositionStart={() => (composing = true)}
          onCompositionEnd={() => {
            composing = false;
            sendText();
          }}
          onFocus={() => setFocused(true)}
          onBlur={() => setFocused(false)}
        />
      </div>
    </section>
  );
}
