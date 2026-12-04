//! Transient notices (mod `UiNotice` / `UiBubble`): confirmations and refused or
//! failed actions. The mod drew one bubble at the pointer; the web stacks them in
//! the top-right corner under the top bar. Each stays three seconds, longer while
//! hovered, and Close dismisses it early.

import { For } from "solid-js";
import { Value } from "../../hub/value";
import { useValue } from "../reactive";
import { Icon } from "./Icon";

export type NoticeTone = "info" | "success" | "danger";

interface Notice {
  readonly id: number;
  readonly text: string;
  readonly tone: NoticeTone;
}

const TIMEOUT_MS = 3000;
const MAX_SHOWN = 4;
const notices = new Value<readonly Notice[]>([]);
const timers = new Map<number, ReturnType<typeof setTimeout>>();
let nextId = 1;

/** Capitalized like the mod's notices, which start with lowercase sentences. */
export function showNotice(text: string, tone: NoticeTone = "info"): void {
  const trimmed = text.trim();
  if (!trimmed) return;
  const notice = { id: nextId++, text: trimmed[0]!.toUpperCase() + trimmed.slice(1), tone };
  const kept = notices.get().filter((each) => each.text !== notice.text || each.tone !== tone);
  for (const dropped of notices.get().filter((each) => !kept.includes(each))) stop(dropped.id);
  const next = [...kept, notice];
  for (const old of next.slice(0, Math.max(0, next.length - MAX_SHOWN))) stop(old.id);
  notices.set(next.slice(-MAX_SHOWN));
  schedule(notice.id);
}

export function dismissNotice(id: number): void {
  stop(id);
  notices.set(notices.get().filter((each) => each.id !== id));
}

function schedule(id: number): void {
  stop(id);
  timers.set(id, setTimeout(() => dismissNotice(id), TIMEOUT_MS));
}

function stop(id: number): void {
  const timer = timers.get(id);
  if (timer !== undefined) clearTimeout(timer);
  timers.delete(id);
}

export function Notices() {
  const shown = useValue(notices);
  return (
    <div class="notices" role="status" aria-live="polite">
      <For each={shown()} keyed={(notice) => notice.id}>
        {(notice) => (
          <div class={["notice", notice().tone]} role={notice().tone === "danger" ? "alert" : undefined}
            onMouseEnter={() => stop(notice().id)} onMouseLeave={() => schedule(notice().id)}>
            <span class="notice-text">{notice().text}</span>
            <button type="button" class="notice-close" aria-label="Dismiss" onClick={() => dismissNotice(notice().id)}>
              <Icon slot="cross" />
            </button>
          </div>
        )}
      </For>
    </div>
  );
}
