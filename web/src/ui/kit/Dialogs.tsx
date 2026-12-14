//! Overlay host: renders the stack of menus and modal dialogs from `overlay.ts`.
//!
//! The dialog frame owns window lifetime: a title lane with an optional
//! close cross, Escape, Tab kept inside the dialog, and focus
//! returned to whatever held it before the dialog opened. Escape and the cross ask
//! before dropping a draft the body registered (`draftGuard.ts`). Every dialog moves by its
//! title (`UiWindow.draggable`); those opened `resizable` also get a corner grip.

import { createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { useValue } from "../reactive";
import { DEFAULT_MIN_SIZE, moveRect, type Rect, resizeRect, type Size } from "./dialogGeometry";
import { closeOrAsk, DialogDrafts, DialogDraftsCtx } from "./draftGuard";
import { tabbables, trapTarget } from "./focusTrap";
import { Icon } from "./Icon";
import { MenuFrame } from "./Menu";
import { closeOverlay, type Overlay, overlays } from "./overlay";

export function Overlays() {
  const list = useValue(overlays);
  return (
    <For each={list()} keyed={(o) => o.id}>
      {(overlay) => (
        <Show
          when={overlay().kind === "menu"}
          fallback={<DialogFrame overlay={overlay() as Extract<Overlay, { kind: "dialog" }>} />}
        >
          <MenuFrame overlay={overlay() as Extract<Overlay, { kind: "menu" }>} />
        </Show>
      )}
    </For>
  );
}

function DialogFrame(props: { overlay: Extract<Overlay, { kind: "dialog" }> }) {
  const app = useApp();
  let el!: HTMLDivElement;
  const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const focusRequest = app.workspace.focusRequest.get();
  const close = () => {
    closeOverlay(props.overlay.id);
    // Another dialog underneath takes focus back itself; otherwise return it, unless the
    // dialog moved the workspace on (a new agent's terminal): then that pane takes it.
    if (overlays.get().some((o) => o.kind === "dialog")) {
      const below = document.querySelectorAll<HTMLElement>(".dialog");
      const top = below[below.length - 1];
      if (top) tabbables(top)[0]?.focus();
    } else if (
      app.workspace.focusRequest.get() === focusRequest &&
      previousFocus?.isConnected &&
      previousFocus !== document.body
    )
      previousFocus.focus();
    else app.workspace.requestFocus();
  };
  const drafts = new DialogDrafts();
  const dismiss = () => {
    if (!el.querySelector('form[aria-busy="true"]')) closeOrAsk(drafts.unsaved(), close);
  };
  onSettled(() => {
    const first =
      el.querySelector<HTMLElement>("[autofocus], .dialog-body input, .dialog-body textarea, .dialog-body select") ??
      el.querySelector<HTMLElement>(".dialog-actions .btn.primary, .dialog-actions .btn.danger") ??
      tabbables(el)[0];
    first?.focus();
  });
  // Only at the edges of what Tab visits does focus need redirecting; elsewhere the
  // browser's own order stays inside the dialog.
  const trapTab = (e: KeyboardEvent) => {
    const fields = tabbables(el);
    const next = trapTarget(fields.length, fields.indexOf(document.activeElement as HTMLElement), e.shiftKey);
    if (next === null) return;
    e.preventDefault();
    fields[next]!.focus();
  };
  // Geometry stays with the stylesheet (centred, natural size) until the first move or
  // resize; from then on the frame is placed and sized explicitly.
  const [rect, setRect] = createSignal<Rect | null>(null);
  let minSize: Size = DEFAULT_MIN_SIZE;
  const viewport = (): Size => ({ width: window.innerWidth, height: window.innerHeight });
  const currentRect = (): Rect => {
    const box = el.getBoundingClientRect();
    return { x: box.left, y: box.top, width: box.width, height: box.height };
  };
  const track = (e: PointerEvent, apply: (start: Rect, dx: number, dy: number) => Rect) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const start = rect() ?? currentRect();
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    const move = (m: PointerEvent) => setRect(apply(start, m.clientX - e.clientX, m.clientY - e.clientY));
    const end = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", end);
      handle.removeEventListener("pointercancel", end);
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", end);
    handle.addEventListener("pointercancel", end);
  };
  const startMove = (e: PointerEvent) => {
    if ((e.target as HTMLElement).closest("button")) return;
    const titleHeight = (e.currentTarget as HTMLElement).offsetHeight;
    track(e, (start, dx, dy) => moveRect(start, dx, dy, viewport(), titleHeight));
  };
  const startResize = (e: PointerEvent) => track(e, (start, dx, dy) => resizeRect(start, dx, dy, minSize, viewport()));
  // Keep a placed dialog reachable when the window shrinks.
  const refit = () => {
    const placed = rect();
    if (!placed) return;
    const titleHeight = el.querySelector<HTMLElement>(".dialog-title")?.offsetHeight ?? 0;
    const sized = props.overlay.resizable ? resizeRect(placed, 0, 0, minSize, viewport()) : placed;
    setRect(moveRect(sized, 0, 0, viewport(), titleHeight));
  };
  onSettled(() => {
    window.addEventListener("resize", refit);
    return () => window.removeEventListener("resize", refit);
  });
  onSettled(() => {
    const min = props.overlay.minSize;
    if (min === "initial") {
      const box = el.getBoundingClientRect();
      minSize = { width: box.width, height: box.height };
    } else if (min) minSize = min;
  });
  const frameStyle = () => {
    const placed = rect();
    if (!placed) return undefined;
    return {
      position: "fixed" as const,
      left: `${placed.x}px`,
      top: `${placed.y}px`,
      ...(props.overlay.resizable
        ? { width: `${placed.width}px`, height: `${placed.height}px`, "max-height": "none" }
        : {}),
    };
  };
  return (
    // A press outside does not close the dialog (`UiWindow.closeOnClickedOutside = false`);
    // the backdrop only absorbs input around it.
    <div class="dialog-backdrop">
      <div
        ref={el}
        class={["dialog", { wide: props.overlay.wide, sized: !!props.overlay.resizable && rect() !== null }]}
        style={frameStyle()}
        role="dialog"
        aria-modal="true"
        aria-label={props.overlay.title}
        onKeyDown={(e) => {
          if (e.key === "Tab") trapTab(e);
          if (e.key === "Escape" && !e.defaultPrevented) {
            e.preventDefault();
            e.stopPropagation();
            dismiss();
          }
        }}
      >
        <header class="dialog-title" onPointerDown={startMove}>
          <span class="dialog-title-text">{props.overlay.title}</span>
          <Show when={props.overlay.closable}>
            <button type="button" class="dialog-close" aria-label="Close" title="Close" tabindex="-1" onClick={dismiss}>
              <Icon slot="cross" />
            </button>
          </Show>
        </header>
        <div class="dialog-body">
          <DialogDraftsCtx value={drafts}>{props.overlay.render(close)}</DialogDraftsCtx>
        </div>
        <Show when={props.overlay.resizable}>
          <div class="dialog-grip" aria-hidden="true" onPointerDown={startResize} />
        </Show>
      </div>
    </div>
  );
}
