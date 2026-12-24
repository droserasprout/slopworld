//! Popup menu rendering: one fixed panel per open level of a `MenuTree`.
//!
//! The model owns selection and the open chain; this file owns DOM measurement,
//! placement, the submenu hover delay, pointer input and focus return. On a narrow screen a
//! menu with a `sheet` heading takes the bottom edge instead, each submenu over the last.

import type { JSX } from "@solidjs/web";
import { For, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { Value } from "../../hub/value";
import { narrowScreen } from "../../platform/narrow";
import { chordOf, normalizeChord, shortcutLabel } from "../../workspace/commands";
import { useValue } from "../reactive";
import { Icon } from "./Icon";
import {
  type Box,
  isChecked,
  type MenuLevel,
  MenuTree,
  placeRoot,
  placeSubmenu,
  SUBMENU_DELAY_MS,
  selectable,
} from "./menuModel";
import { closeOverlay, type MenuItem, type Overlay } from "./overlay";

type MenuOverlay = Extract<Overlay, { kind: "menu" }>;

export function MenuFrame(props: { overlay: MenuOverlay }) {
  const app = useApp();
  const version = new Value(0);
  const tick = useValue(version);
  const panels: HTMLDivElement[] = [];
  let root!: HTMLDivElement;
  let hoverTimer: ReturnType<typeof setTimeout> | undefined;
  let focused = false;
  // Focus goes back where it was (a selector in a form, a terminal) when the menu closes.
  const previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;

  // The overlay is fixed for this menu's lifetime; read it once, outside tracking.
  const overlay = untrack(() => props.overlay);
  const sheet = narrowScreen.get() ? overlay.sheet : undefined;
  // Item lists are built from live state, but only when a level opens or refreshes;
  // the tree is not a tracking scope.
  const tree = untrack(
    () =>
      new MenuTree(overlay.items, {
        close: () => {
          clearTimeout(hoverTimer);
          closeOverlay(overlay.id);
          if (overlay.keepFocus) return;
          if (previousFocus?.isConnected && previousFocus !== document.body) previousFocus.focus();
          else app.workspace.requestFocus();
        },
        changed: () => version.set(version.get() + 1),
      }),
  );

  const rowTop = (depth: number, index: number): number =>
    panels[depth]?.querySelector<HTMLElement>(`[data-index="${index}"]`)?.getBoundingClientRect().top ?? 0;

  // Place every level after each change: the root at its point or anchor, each
  // submenu beside its parent row, clear of the levels above it.
  const layout = () => {
    const screen = { width: innerWidth, height: innerHeight };
    const boxes: Box[] = [];
    tree.levels.forEach((level, depth) => {
      const panel = panels[depth];
      if (!panel) return;
      if (sheet) {
        Object.assign(panel.style, { opacity: "", pointerEvents: "" });
        return;
      }
      const size = { width: panel.offsetWidth, height: panel.offsetHeight };
      const box =
        depth === 0
          ? placeRoot(size, overlay.at, screen)
          : placeSubmenu(boxes[depth - 1]!, boxes.slice(0, depth - 1), size, level.anchorY, screen);
      boxes.push(box);
      Object.assign(panel.style, {
        left: `${box.x}px`,
        top: `${box.y}px`,
        minWidth: `${box.width}px`,
        opacity: "",
        pointerEvents: "",
      });
    });
    // A panel stays transparent until placed; the root takes the keyboard on its
    // first placement. Opacity, not visibility: WebKitGTK leaves rows of a panel
    // that turns visible unpainted until hovered.
    if (!focused && panels[0]) {
      focused = true;
      if (!overlay.keepFocus) panels[0].focus();
    }
    if (tree.keyboard) {
      const level = tree.active;
      panels[tree.levels.length - 1]
        ?.querySelector(`[data-index="${level.selected}"]`)
        ?.scrollIntoView({ block: "nearest" });
    }
  };

  onSettled(() => {
    const unsubscribe = version.subscribe(() => requestAnimationFrame(layout));
    requestAnimationFrame(layout);
    // Pointer events, not mouse events: views that cancel `pointerdown` (the terminal)
    // suppress the compatibility `mousedown`, so a press there would leave the menu open.
    const away = (e: PointerEvent) => {
      if (root.contains(e.target as Node) || overlay.source?.contains(e.target as Node)) return;
      tree.closeTree();
    };
    // The soft keyboard changes only the height: keep the menu and fit it again.
    let width = window.innerWidth;
    const resize = () => {
      if (window.innerWidth === width) return requestAnimationFrame(layout);
      width = window.innerWidth;
      tree.closeTree();
    };
    // The root takes focus a frame after it opens, and whatever opened it (a closing
    // palette) may move focus after that. Escape still dismisses the menu from there.
    const onEscape = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || root.contains(document.activeElement)) return;
      e.preventDefault();
      e.stopPropagation();
      tree.closeTree();
    };
    window.addEventListener("pointerdown", away, true);
    window.addEventListener("keydown", onEscape, true);
    window.addEventListener("resize", resize);
    return () => {
      clearTimeout(hoverTimer);
      unsubscribe();
      window.removeEventListener("pointerdown", away, true);
      window.removeEventListener("keydown", onEscape, true);
      window.removeEventListener("resize", resize);
    };
  });

  const enter = (depth: number, index: number, item: MenuItem) => {
    tree.hover(depth, index);
    clearTimeout(hoverTimer);
    const level = tree.levels[depth]!;
    if (!item.children || item.disabled) {
      tree.closeBelow(depth);
      return;
    }
    if (level.open === index) return;
    // During the delay the last submenu stays open, so brief pointer movement across
    // rows does not flicker it.
    hoverTimer = setTimeout(() => {
      if (!tree.closed && tree.levels[depth]?.selected === index) tree.openChild(depth, index, rowTop(depth, index));
    }, SUBMENU_DELAY_MS);
  };

  const press = (e: MouseEvent, depth: number, index: number, item: MenuItem) => {
    if (!selectable(item) || item.input) return;
    clearTimeout(hoverTimer);
    // Toggle submenu rows: the label runs the toggle, the arrow opens the list.
    const onArrow = (e.target as HTMLElement).closest(".menu-arrow") !== null;
    if (item.children && (!item.toggle || onArrow)) {
      tree.levels[depth]!.selected = index;
      tree.openChild(depth, index, rowTop(depth, index));
      return;
    }
    tree.activate(depth, index);
  };

  const onKeyDown = (e: KeyboardEvent) => {
    const inputFocused = (e.target as HTMLElement).matches?.("input");
    const depth = tree.levels.length - 1;
    const pageRow = panels[depth]?.querySelector<HTMLElement>(".menu-item");
    const pageSize = Math.floor((panels[depth]?.clientHeight ?? 0) / Math.max(1, pageRow?.offsetHeight ?? 24));
    const chord = chordOf(e);
    const press = { key: e.key, chord: chord ? normalizeChord(chord) : undefined };
    const outcome = tree.key(press, pageSize, !!inputFocused, rowTop);
    if (outcome === "handled") {
      e.preventDefault();
      e.stopPropagation();
    }
  };

  const levels = () => (tick(), [...tree.levels]);
  return (
    <div ref={root} class="menu-root" onKeyDown={onKeyDown}>
      <Show when={sheet}>
        {/* A click, not the press before it: the row underneath must not get the tap. */}
        <div class="menu-backdrop" onClick={() => tree.closeTree()} />
      </Show>
      <For each={levels()}>
        {(level, depth) => (
          <MenuPanel
            level={level}
            depth={depth()}
            sheet={sheet}
            parent={depth() > 0 ? levels()[depth() - 1]?.items[levels()[depth() - 1]!.open]?.label : undefined}
            tick={tick}
            tree={tree}
            ref={(el) => (panels[untrack(depth)] = el)}
            enter={enter}
            press={press}
          />
        )}
      </For>
    </div>
  );
}

function MenuPanel(props: {
  level: MenuLevel;
  depth: number;
  /** The heading of a menu drawn as a sheet. */
  sheet?: () => JSX.Element;
  /** The row this submenu hangs from. */
  parent?: string;
  tick: () => number;
  tree: MenuTree;
  ref: (el: HTMLDivElement) => void;
  enter: (depth: number, index: number, item: MenuItem) => void;
  press: (e: MouseEvent, depth: number, index: number, item: MenuItem) => void;
}) {
  const items = () => (props.tick(), props.level.items);
  const ticks = () => items().some((item) => item.checked !== undefined);
  const icons = () => items().some((item) => item.icon);
  return (
    <div
      ref={props.ref}
      class={["menu", { submenu: props.depth > 0, sheet: !!props.sheet }]}
      role="menu"
      tabindex="-1"
      style={{ opacity: "0", "pointer-events": "none" }}
    >
      <Show when={props.sheet}>
        {(head) => (
          <header class="menu-sheet-head">
            <Show when={props.depth > 0} fallback={head()()}>
              <button
                type="button"
                class="topbar-button"
                aria-label="Back"
                onClick={() => props.tree.closeBelow(props.depth - 1)}
              >
                <Icon slot="arrow_left" />
              </button>
              <b>{props.parent}</b>
            </Show>
          </header>
        )}
      </Show>
      <Show when={items().length > 0} fallback={<div class="menu-empty">Nothing here</div>}>
        <For each={items()}>
          {(item, index) => (
            <Show
              when={!item.separator && !item.heading}
              fallback={
                item.heading ? (
                  <div class="menu-heading" role="presentation">
                    {item.label}
                  </div>
                ) : (
                  <div class="menu-separator" role="separator" />
                )
              }
            >
              <Show when={!item.input} fallback={<MenuInput item={item} index={index()} />}>
                <Show when={!item.buttons} fallback={<MenuButtons item={item} index={index()} tree={props.tree} />}>
                  <div
                    data-index={index()}
                    role={item.checked !== undefined ? "menuitemcheckbox" : "menuitem"}
                    aria-checked={
                      item.checked !== undefined
                        ? isChecked(item)
                          ? "true"
                          : item.mixed
                            ? "mixed"
                            : "false"
                        : undefined
                    }
                    aria-disabled={item.disabled ? "true" : undefined}
                    aria-haspopup={item.children ? "menu" : undefined}
                    aria-keyshortcuts={item.chord}
                    title={item.tip}
                    data-tone={item.tone}
                    class={[
                      "menu-item",
                      {
                        danger: item.danger,
                        disabled: item.disabled,
                        active: (props.tick(), props.level.selected === index()),
                        keyboard: (props.tick(), props.tree.keyboard),
                        open: (props.tick(), props.level.open === index()),
                      },
                    ]}
                    onMouseEnter={() => props.enter(props.depth, index(), item)}
                    onMouseDown={(e) => e.preventDefault()}
                    onClick={(e) => props.press(e, props.depth, index(), item)}
                  >
                    <Show when={ticks()}>
                      <span class="menu-tick" aria-hidden="true">
                        {(props.tick(), isChecked(item)) ? (
                          <Icon slot="check" />
                        ) : item.mixed ? (
                          <Icon slot="remove" />
                        ) : (
                          ""
                        )}
                      </span>
                    </Show>
                    <Show when={icons()}>
                      <span class="menu-icon" aria-hidden="true">
                        <Show when={item.icon}>{(slot) => <Icon slot={slot()} />}</Show>
                      </span>
                    </Show>
                    <span class="menu-label">{item.label}</span>
                    <Show when={item.detail}>
                      <span class="menu-detail">{item.detail}</span>
                    </Show>
                    <Show when={item.chord}>
                      {/* Out of the row's name: "Stop", not "Stop S". */}
                      {(chord) => (
                        <kbd class="key-chip" aria-hidden="true">
                          {shortcutLabel(chord())}
                        </kbd>
                      )}
                    </Show>
                    <Show when={item.children}>
                      <span class={["menu-arrow", { split: !!item.toggle }]} aria-hidden="true">
                        <Icon slot="chevron_right" />
                      </span>
                    </Show>
                  </div>
                </Show>
              </Show>
            </Show>
          )}
        </For>
      </Show>
    </div>
  );
}

/** A row of icon buttons; a press closes the whole menu before the action runs. */
function MenuButtons(props: { item: MenuItem; index: number; tree: MenuTree }) {
  return (
    <div class="menu-buttons" data-index={props.index} role="group" aria-label={props.item.label}>
      <For each={props.item.buttons}>
        {(button) => (
          <button
            type="button"
            class="menu-button"
            title={button.tip}
            aria-label={button.tip}
            disabled={button.disabled}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              props.tree.closeTree();
              button.run();
            }}
          >
            <Icon slot={button.icon} />
          </button>
        )}
      </For>
    </div>
  );
}

/** An editable row: the row owns its text, the feature validates and submits. */
function MenuInput(props: { item: MenuItem; index: number }) {
  const input = props.item.input!;
  const error = new Value<string | null>(null);
  const message = useValue(error);
  let field!: HTMLInputElement;
  const submit = () => {
    const value = field.value.trim();
    const problem = input.validate?.(value) ?? null;
    error.set(problem);
    if (problem !== null) return;
    input.submit(value);
    field.value = "";
  };
  return (
    <div class="menu-input" data-index={props.index}>
      <input
        ref={field}
        class={["input", { invalid: !!message() }]}
        placeholder={input.placeholder}
        title={message() ?? undefined}
        spellcheck={false}
        autocomplete="off"
        onKeyDown={(e) => {
          if (e.key !== "Enter") return;
          e.preventDefault();
          e.stopPropagation();
          submit();
        }}
      />
    </div>
  );
}
