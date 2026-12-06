//! The browser clipboard and Linux desktop selections. PRIMARY is also kept
//! in-process so the same gestures work in browsers and when the host lacks a PRIMARY offer.

import { invoke } from "@tauri-apps/api/core";

export type ClipboardHost = "browser" | "tauri";
export type ClipboardSelection = "clipboard" | "primary";

let primary = "";
let nativeQueue: Promise<unknown> = Promise.resolve();

function native<T>(command: string, args: Record<string, unknown>, current?: () => boolean): Promise<T | undefined> {
  const call = nativeQueue.then(() => (!current || current() ? invoke<T>(command, args) : undefined));
  nativeQueue = call.catch(() => undefined);
  return call;
}

export async function writeClipboard(
  host: ClipboardHost,
  selection: ClipboardSelection,
  text: string,
  current?: () => boolean,
): Promise<void> {
  if (current && !current()) return;
  if (selection === "primary") primary = text;
  if (host === "browser") {
    if (selection === "clipboard") await navigator.clipboard.writeText(text);
    return;
  }
  try {
    await native("terminal_clipboard_write", { selection, text }, current);
  } catch (error) {
    if (selection === "clipboard") throw error;
  }
}

export async function readClipboard(host: ClipboardHost, selection: ClipboardSelection): Promise<string> {
  if (host === "browser") return selection === "primary" ? primary : navigator.clipboard.readText();
  try {
    const text = await native<string | null>("terminal_clipboard_read", { selection });
    return text ?? (selection === "primary" ? primary : "");
  } catch (error) {
    if (selection === "primary") return primary;
    throw error;
  }
}

/** Image types the daemon imports for an agent (`sandbox/images.rs`), in preference order. */
const PASTE_IMAGE_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"] as const;
/** The daemon's import limit. */
export const MAX_PASTE_IMAGE_BYTES = 20 * 1024 * 1024;

/** A paste the user should hear about rather than lose: its message is shown as is. */
export class PasteRefused extends Error {}

/**
 * The clipboard image to upload, or why none can be: an image type the daemon does
 * not import, or one past its size limit. `undefined` when nothing is an image.
 */
export function choosePasteImage<T extends { readonly type: string; readonly size: number }>(
  files: readonly T[],
): T | PasteRefused | undefined {
  const images = files.filter((file) => file.type.startsWith("image/"));
  if (!images.length) return undefined;
  const image = PASTE_IMAGE_TYPES.map((type) => images.find((file) => file.type === type)).find(Boolean);
  if (!image) return new PasteRefused("Paste a PNG, JPEG, GIF or WebP image");
  if (image.size > MAX_PASTE_IMAGE_BYTES) return new PasteRefused("Clipboard image exceeds 20 MiB");
  return image;
}

/** The clipboard's image bytes for an agent paste; throws `PasteRefused` for one it cannot take. */
export async function readClipboardImage(host: ClipboardHost): Promise<Uint8Array | undefined> {
  if (host === "tauri") {
    const bytes = await native<ArrayBuffer | null>("terminal_clipboard_png", {});
    if (bytes && bytes.byteLength > MAX_PASTE_IMAGE_BYTES) throw new PasteRefused("Clipboard image exceeds 20 MiB");
    return bytes ? new Uint8Array(bytes) : undefined;
  }
  const items = await navigator.clipboard.read();
  const types = items.flatMap((item) => item.types.map((type) => ({ item, type })));
  if (!types.some(({ type }) => type.startsWith("image/"))) return undefined;
  const found = PASTE_IMAGE_TYPES.map((type) => types.find((entry) => entry.type === type)).find(Boolean);
  if (!found) throw new PasteRefused("Paste a PNG, JPEG, GIF or WebP image");
  const blob = await found.item.getType(found.type);
  const chosen = choosePasteImage([{ type: found.type, size: blob.size }]);
  if (chosen instanceof PasteRefused) throw chosen;
  return new Uint8Array(await blob.arrayBuffer());
}

/** Each queued read retains its position, while a changed focus/run discards its input. */
export class PasteQueue {
  #tail: Promise<void> | null = null;
  #revision = 0;

  reset(): void {
    this.#tail = null;
    this.#revision++;
  }

  /**
   * Keystrokes following a paste wait behind it, with no delay on the normal input path.
   * `discarded` runs instead of `run` when a reset dropped the queued input.
   */
  perform(run: () => void, discarded?: () => void): void {
    if (!this.#tail) {
      run();
      return;
    }
    const revision = this.#revision;
    this.#enqueue(
      this.#tail.then(() => {
        if (revision === this.#revision) run();
        else discarded?.();
      }),
    );
  }

  #enqueue(task: Promise<void>): void {
    const tail = task
      .catch(() => undefined)
      .then(() => {
        if (this.#tail === tail) this.#tail = null;
      });
    this.#tail = tail;
  }

  submit<T>(
    read: Promise<T>,
    current: () => boolean,
    deliver: (value: T) => unknown,
    failed: (error: unknown) => void,
  ): void {
    const revision = this.#revision;
    const result = read.then(
      (value) => ({ ok: true as const, value }),
      (error: unknown) => ({ ok: false as const, error }),
    );
    this.#enqueue(
      (this.#tail ?? Promise.resolve()).then(async () => {
        const next = await result;
        if (revision !== this.#revision || !current()) return;
        if (next.ok) await deliver(next.value);
        else failed(next.error);
      }),
    );
  }
}

/**
 * Whether a session's agent takes a pasted image: Codex and Claude Code attach the path
 * the daemon stages. Decided by the command preset's app (`claude/recommended`);
 * the launch's `agent` is a resolved command line.
 * Host shells and unknown sessions never receive an image.
 */
export function acceptsImagePaste(session: { host: boolean; launch?: { commandPreset: string } } | undefined): boolean {
  if (!session || session.host) return false;
  const app = session.launch?.commandPreset.split("/")[0];
  return app === "codex" || app === "claude";
}

/** What a middle-click lands on; `Element.closest` is all the guard needs. */
export interface MiddleClickTarget {
  closest(selector: string): unknown;
}

/**
 * Whether a middle-click may keep the browser's default action. Firefox on Linux pastes
 * PRIMARY into the focused field on a middle-click anywhere, so a click on the sidebar
 * would type into the terminal behind it. Fields and links keep their own middle-click
 * (paste where clicked, open in a new tab); everywhere else SlopWorld decides.
 */
export function middleClickDefaultAllowed(target: MiddleClickTarget | null): boolean {
  return !!target?.closest("input, textarea, [contenteditable=''], [contenteditable='true'], a[href]");
}

/** Cancels the default of middle-clicks outside fields and links (see above). */
export function guardMiddleClickPaste(root: Document = document): void {
  root.addEventListener(
    "auxclick",
    (event) => {
      if (event.button !== 1) return;
      const target = event.target instanceof Element ? event.target : null;
      if (!middleClickDefaultAllowed(target)) event.preventDefault();
    },
    true,
  );
}
