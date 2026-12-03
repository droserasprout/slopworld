//! Overlay rendering: menus and modal dialogs, plus small reusable dialog bodies.

import { For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { useValue } from "../reactive";
import { Button } from "./Fields";
import { closeOverlay, openMenu, overlays, type MenuItem, type Overlay } from "./overlay";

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

function MenuFrame(props: { overlay: Extract<Overlay, { kind: "menu" }> }) {
  const app = useApp();
  let el!: HTMLDivElement;
  const close = () => closeOverlay(props.overlay.id);
  onSettled(() => {
    // Keep the menu on screen.
    const box = el.getBoundingClientRect();
    if (box.right > innerWidth) el.style.left = `${Math.max(4, innerWidth - box.width - 4)}px`;
    if (box.bottom > innerHeight) el.style.top = `${Math.max(4, innerHeight - box.height - 4)}px`;
    el.focus();
    const away = (e: MouseEvent) => {
      if (!el.contains(e.target as Node)) close();
    };
    window.addEventListener("mousedown", away, true);
    return () => window.removeEventListener("mousedown", away, true);
  });
  const choose = (item: MenuItem) => {
    if (item.disabled || item.separator) return;
    if (item.children) {
      const box = el.getBoundingClientRect();
      openMenu(box.left, box.top, item.children());
      return;
    }
    close();
    item.run?.();
    app.workspace.requestFocus();
  };
  return (
    <div
      ref={el}
      class="menu"
      role="menu"
      tabindex="-1"
      style={{ left: `${props.overlay.x}px`, top: `${props.overlay.y}px` }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          close();
          app.workspace.requestFocus();
        }
      }}>
      <For each={props.overlay.items}>
        {(item) => (
          <Show when={!item.separator} fallback={<div class="menu-separator" />}>
            <button
              type="button"
              role="menuitem"
              class={["menu-item", { danger: item.danger }]}
              disabled={item.disabled}
              onClick={() => choose(item)}>
              <span>{item.label}</span>
              <Show when={item.detail || item.children}>
                <span class="menu-detail">{item.children ? "▸" : item.detail}</span>
              </Show>
            </button>
          </Show>
        )}
      </For>
    </div>
  );
}

function DialogFrame(props: { overlay: Extract<Overlay, { kind: "dialog" }> }) {
  const app = useApp();
  let el!: HTMLDivElement;
  const close = () => {
    closeOverlay(props.overlay.id);
    app.workspace.requestFocus();
  };
  onSettled(() => {
    const first = el.querySelector<HTMLElement>("input, textarea, select, button.primary, button");
    first?.focus();
  });
  return (
    <div class="dialog-backdrop" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div
        ref={el}
        class={["dialog", { wide: props.overlay.wide }]}
        role="dialog"
        aria-label={props.overlay.title}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            close();
          }
        }}>
        <header class="dialog-title">{props.overlay.title}</header>
        <div class="dialog-body">{props.overlay.render(close)}</div>
      </div>
    </div>
  );
}

export function ConfirmBody(props: { message: string; action: string; danger: boolean; close: () => void; run: () => void }) {
  return (
    <>
      <p class="dialog-message">{props.message}</p>
      <footer class="dialog-actions">
        <Button onClick={props.close}>Cancel</Button>
        <Button
          kind={props.danger ? "danger" : "primary"}
          onClick={() => {
            props.close();
            props.run();
          }}>
          {props.action}
        </Button>
      </footer>
    </>
  );
}
