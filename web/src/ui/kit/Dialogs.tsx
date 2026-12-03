//! Overlay host: renders the stack of menus and modal dialogs from `overlay.ts`.
//!
//! The dialog frame owns window lifetime (`UiWindow`): a title lane with an optional
//! close cross, Escape, Tab kept inside the dialog (`FieldFocusScope`), and focus
//! returned to whatever held it before the dialog opened.

import { For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { useValue } from "../reactive";
import { MenuFrame } from "./Menu";
import { closeOverlay, overlays, type Overlay } from "./overlay";

export function Overlays() {
  const list = useValue(overlays);
  return (
    <For each={list()} keyed={(o) => o.id}>
      {(overlay) => (
        <Show when={overlay().kind === "menu"} fallback={<DialogFrame overlay={overlay() as Extract<Overlay, { kind: "dialog" }>} />}>
          <MenuFrame overlay={overlay() as Extract<Overlay, { kind: "menu" }>} />
        </Show>
      )}
    </For>
  );
}

const FOCUSABLE = "input:not([disabled]), textarea:not([disabled]), select:not([disabled]), button:not([disabled]), [tabindex]:not([tabindex='-1'])";

function DialogFrame(props: { overlay: Extract<Overlay, { kind: "dialog" }> }) {
  const app = useApp();
  let el!: HTMLDivElement;
  const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const close = () => {
    closeOverlay(props.overlay.id);
    // Another dialog underneath takes focus back itself; otherwise return it.
    if (overlays.get().some((o) => o.kind === "dialog")) {
      const below = document.querySelectorAll<HTMLElement>(".dialog");
      below[below.length - 1]?.querySelector<HTMLElement>(FOCUSABLE)?.focus();
    } else if (previousFocus?.isConnected && previousFocus !== document.body) previousFocus.focus();
    else app.workspace.requestFocus();
  };
  const dismiss = () => {
    if (!el.querySelector('form[aria-busy="true"]')) close();
  };
  onSettled(() => {
    const first =
      el.querySelector<HTMLElement>("[autofocus], .dialog-body input, .dialog-body textarea, .dialog-body select") ??
      el.querySelector<HTMLElement>(".dialog-actions .btn.primary, .dialog-actions .btn.danger") ??
      el.querySelector<HTMLElement>(FOCUSABLE);
    first?.focus();
  });
  const trapTab = (e: KeyboardEvent) => {
    const fields = [...el.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((field) => field.offsetParent !== null);
    if (fields.length === 0) return;
    const at = fields.indexOf(document.activeElement as HTMLElement);
    const next = e.shiftKey ? (at <= 0 ? fields.length - 1 : at - 1) : at < 0 || at === fields.length - 1 ? 0 : at + 1;
    if ((e.shiftKey && at <= 0) || (!e.shiftKey && (at < 0 || at === fields.length - 1))) {
      e.preventDefault();
      fields[next]!.focus();
    }
  };
  return (
    <div class="dialog-backdrop" onMouseDown={(e) => e.target === e.currentTarget && props.overlay.closable && dismiss()}>
      <div
        ref={el}
        class={["dialog", { wide: props.overlay.wide }]}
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
        }}>
        <header class="dialog-title">
          <span class="dialog-title-text">{props.overlay.title}</span>
          <Show when={props.overlay.closable}>
            <button type="button" class="dialog-close" aria-label="Close" title="Close" tabindex="-1" onClick={dismiss}>×</button>
          </Show>
        </header>
        <div class="dialog-body">{props.overlay.render(close)}</div>
      </div>
    </div>
  );
}
