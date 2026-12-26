//! Transient notices: confirmations and refused or
//! failed actions, stacked in the top-right corner under the top bar. Each stays three seconds,
//! a failure for as long as its text takes to read, and Close dismisses it early. A notice may
//! carry one action button; it stays longer, and running the action dismisses it. None leaves
//! while it is hovered, pressed or focused, or while the page is hidden. The `notice.focus`
//! command puts the keyboard on the newest one.

import { For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { Value } from "../../hub/value";
import { shortcutLabel } from "../../workspace/commands";
import { useValue } from "../reactive";
import { Icon } from "./Icon";
import { overlays } from "./overlay";

export type NoticeTone = "info" | "success" | "danger";

interface Notice {
  readonly id: number;
  readonly text: string;
  readonly tone: NoticeTone;
  readonly action?: NoticeAction;
}

export interface NoticeAction {
  readonly label: string;
  readonly run: () => void;
}

const TIMEOUT_MS = 3000;
const ACTION_TIMEOUT_MS = 12000;
/** A failure carries the daemon's reason or Git's output: time to notice it, then to read it. */
const FAILURE_TIMEOUT_MS = 6000;
const FAILURE_MS_PER_CHARACTER = 60;
const FAILURE_TIMEOUT_MAX_MS = 20000;
const MAX_SHOWN = 4;
const notices = new Value<readonly Notice[]>([]);
const timers = new Map<number, ReturnType<typeof setTimeout>>();
let nextId = 1;
/** The page is hidden: nobody is reading, so no notice runs out. */
let paused = false;

/** How long a notice stays once nothing holds it. */
export function noticeTimeout(notice: Pick<Notice, "text" | "tone" | "action">): number {
  const reading =
    notice.tone === "danger"
      ? Math.min(FAILURE_TIMEOUT_MS + notice.text.length * FAILURE_MS_PER_CHARACTER, FAILURE_TIMEOUT_MAX_MS)
      : TIMEOUT_MS;
  return notice.action ? Math.max(reading, ACTION_TIMEOUT_MS) : reading;
}

/** A notice is shown for `focusNotice` to reach. */
export const noticeShown = () => notices.get().length > 0;

/** Move the keyboard to the newest notice: its action, else Close. */
export function focusNotice(): void {
  document.querySelector<HTMLElement>(".notice:last-child button")?.focus();
}

/** Capitalized: callers write notices as lowercase sentences. */
export function showNotice(text: string, tone: NoticeTone = "info", action?: NoticeAction): void {
  const trimmed = text.trim();
  if (!trimmed) return;
  const notice = { id: nextId++, text: trimmed[0]!.toUpperCase() + trimmed.slice(1), tone, action };
  const kept = notices.get().filter((each) => each.text !== notice.text || each.tone !== tone);
  for (const dropped of notices.get().filter((each) => !kept.includes(each))) stop(dropped.id);
  const next = [...kept, notice];
  for (const old of next.slice(0, Math.max(0, next.length - MAX_SHOWN))) stop(old.id);
  notices.set(next.slice(-MAX_SHOWN));
  schedule(notice.id);
}

function dismissNotice(id: number): void {
  stop(id);
  notices.set(notices.get().filter((each) => each.id !== id));
}

function schedule(id: number): void {
  stop(id);
  const notice = notices.get().find((each) => each.id === id);
  if (notice && !paused)
    timers.set(
      id,
      setTimeout(() => dismissNotice(id), noticeTimeout(notice)),
    );
}

function stop(id: number): void {
  const timer = timers.get(id);
  if (timer !== undefined) clearTimeout(timer);
  timers.delete(id);
}

export function Notices() {
  const app = useApp();
  const shown = useValue(notices);
  const chord = () => app.commands.keysFor("notice.focus")[0];
  let host!: HTMLDivElement;
  /** What had focus before a notice took it. */
  let before: HTMLElement | null = null;

  /** Dismiss, returning focus the notice held, unless its action moved the workspace on. */
  const leave = (id: number, action?: () => void) => {
    const held = host.contains(document.activeElement);
    const request = app.workspace.focusRequest.get();
    action?.();
    dismissNotice(id);
    if (!held || app.workspace.focusRequest.get() !== request) return;
    if (before?.isConnected) before.focus();
    else if (!overlays.get().length) app.workspace.requestFocus();
  };
  /** Start the timer again once neither the pointer nor focus is on the notice. */
  const release = (id: number, element: HTMLElement) => {
    if (!element.matches(":hover") && !element.contains(document.activeElement)) schedule(id);
  };

  onSettled(() => {
    const onVisibility = () => {
      paused = document.hidden;
      for (const { id } of notices.get()) if (paused) stop(id);
      if (paused) return;
      for (const element of host.querySelectorAll<HTMLElement>("[data-notice]"))
        release(Number(element.dataset.notice), element);
    };
    onVisibility();
    document.addEventListener("visibilitychange", onVisibility);
    return () => document.removeEventListener("visibilitychange", onVisibility);
  });

  return (
    <div class="notices" role="status" aria-live="polite" ref={host}>
      <For each={shown()} keyed={(notice) => notice.id}>
        {(notice) => (
          <div
            class={["notice", notice().tone]}
            role={notice().tone === "danger" ? "alert" : undefined}
            data-notice={notice().id}
            onMouseEnter={() => stop(notice().id)}
            onMouseLeave={(event) => release(notice().id, event.currentTarget)}
            // A finger has no hover: a tap holds the notice until it is dismissed.
            onPointerDown={() => stop(notice().id)}
            onFocusIn={(event) => {
              stop(notice().id);
              const from = event.relatedTarget;
              if (!(from instanceof Node && host.contains(from))) before = from instanceof HTMLElement ? from : null;
            }}
            onFocusOut={(event) => {
              const element = event.currentTarget;
              // `document.activeElement` is the page until the new element has focus.
              queueMicrotask(() => release(notice().id, element));
            }}
            onKeyDown={(event) => {
              if (event.key !== "Escape") return;
              event.preventDefault();
              event.stopPropagation();
              leave(notice().id);
            }}
          >
            <span class="notice-text">{notice().text}</span>
            <Show when={notice().action}>
              {(action) => (
                <button type="button" class="notice-action" onClick={() => leave(notice().id, action().run)}>
                  {action().label}
                </button>
              )}
            </Show>
            <Show when={notice().action && chord()}>
              {(keys) => (
                <kbd class="key-chip" title={`${shortcutLabel(keys())} moves the keyboard here`}>
                  {shortcutLabel(keys())}
                </kbd>
              )}
            </Show>
            <button type="button" class="notice-close" aria-label="Dismiss" onClick={() => leave(notice().id)}>
              <Icon slot="cross" />
            </button>
          </div>
        )}
      </For>
    </div>
  );
}
