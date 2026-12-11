import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import {
  acceptsImagePaste,
  choosePasteImage,
  MAX_PASTE_IMAGE_BYTES,
  PasteQueue,
  PasteRefused,
  readClipboard,
  readClipboardImage,
  writeClipboard,
} from "../src/platform/clipboard";

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const clipboard = { writeText: vi.fn(), readText: vi.fn(), read: vi.fn() };

beforeEach(() => {
  vi.resetAllMocks();
  vi.stubGlobal("navigator", { clipboard });
});
afterEach(() => vi.unstubAllGlobals());

describe("clipboard selections", () => {
  it("keeps a browser's PRIMARY in the page and out of the system clipboard", async () => {
    await writeClipboard("browser", "primary", "selected");
    expect(clipboard.writeText).not.toHaveBeenCalled();
    expect(await readClipboard("browser", "primary")).toBe("selected");
  });

  it("drops a write whose selection is no longer current", async () => {
    await writeClipboard("browser", "clipboard", "stale", () => false);
    expect(clipboard.writeText).not.toHaveBeenCalled();
  });

  it("rechecks a queued desktop write once the one before it ends", async () => {
    let release!: () => void;
    invoke.mockImplementationOnce(() => new Promise<void>((resolve) => (release = resolve)));
    let current = true;
    const first = writeClipboard("tauri", "clipboard", "first");
    const second = writeClipboard("tauri", "clipboard", "second", () => current);
    await settle();
    current = false;
    release();
    await Promise.all([first, second]);
    expect(invoke.mock.calls.map(([, args]) => args.text)).toEqual(["first"]);
  });

  it("falls back to the page's PRIMARY when the host cannot offer one", async () => {
    invoke.mockRejectedValue(new Error("no selection"));
    await writeClipboard("tauri", "primary", "kept");
    expect(await readClipboard("tauri", "primary")).toBe("kept");
    invoke.mockResolvedValue(null);
    expect(await readClipboard("tauri", "primary")).toBe("kept");
  });

  it("reports a failed desktop clipboard, and later calls still run", async () => {
    invoke.mockRejectedValueOnce(new Error("busy"));
    await expect(writeClipboard("tauri", "clipboard", "x")).rejects.toThrow("busy");
    invoke.mockResolvedValueOnce("text");
    expect(await readClipboard("tauri", "clipboard")).toBe("text");
    invoke.mockRejectedValueOnce(new Error("busy"));
    await expect(readClipboard("tauri", "clipboard")).rejects.toThrow("busy");
  });
});

describe("pasted images", () => {
  const image = (type: string, size = 1) => ({ type, size });

  it("prefers the first supported type and ignores other files", () => {
    expect(choosePasteImage([image("text/plain")])).toBeUndefined();
    expect(choosePasteImage([image("image/webp"), image("image/png")])).toEqual(image("image/png"));
  });

  it("refuses unsupported types, and sizes past the daemon's limit", () => {
    expect(choosePasteImage([image("image/tiff")])).toBeInstanceOf(PasteRefused);
    expect(choosePasteImage([image("image/png", MAX_PASTE_IMAGE_BYTES)])).toEqual(
      image("image/png", MAX_PASTE_IMAGE_BYTES),
    );
    expect(choosePasteImage([image("image/png", MAX_PASTE_IMAGE_BYTES + 1)])).toBeInstanceOf(PasteRefused);
  });

  const item = (type: string, blob: unknown = new Blob([new Uint8Array([1, 2])])) => ({
    types: [type],
    getType: vi.fn(async () => blob),
  });

  it("reads a browser's image, or nothing when the clipboard holds text", async () => {
    clipboard.read.mockResolvedValueOnce([item("text/plain")]);
    expect(await readClipboardImage("browser")).toBeUndefined();
    clipboard.read.mockResolvedValueOnce([item("text/html"), item("image/png")]);
    expect(await readClipboardImage("browser")).toEqual(new Uint8Array([1, 2]));
  });

  it("refuses a browser's unsupported or oversized image", async () => {
    clipboard.read.mockResolvedValueOnce([item("image/svg+xml")]);
    await expect(readClipboardImage("browser")).rejects.toBeInstanceOf(PasteRefused);
    clipboard.read.mockResolvedValueOnce([item("image/png", { size: MAX_PASTE_IMAGE_BYTES + 1 })]);
    await expect(readClipboardImage("browser")).rejects.toBeInstanceOf(PasteRefused);
  });

  it("reads the desktop's image under the same limit", async () => {
    invoke.mockResolvedValueOnce(null);
    expect(await readClipboardImage("tauri")).toBeUndefined();
    invoke.mockResolvedValueOnce(new Uint8Array([7]).buffer);
    expect(await readClipboardImage("tauri")).toEqual(new Uint8Array([7]));
    invoke.mockResolvedValueOnce({ byteLength: MAX_PASTE_IMAGE_BYTES + 1 });
    await expect(readClipboardImage("tauri")).rejects.toBeInstanceOf(PasteRefused);
  });

  it("goes only to sandboxed Claude and Codex agents", () => {
    const session = (host: boolean, commandPreset: string) => ({ host, launch: { commandPreset } });
    expect(acceptsImagePaste(session(false, "claude"))).toBe(true);
    expect(acceptsImagePaste(session(false, "codex"))).toBe(true);
    expect(acceptsImagePaste(session(false, "shell"))).toBe(false);
    expect(acceptsImagePaste(session(true, "claude"))).toBe(false);
    expect(acceptsImagePaste({ host: false })).toBe(false);
    expect(acceptsImagePaste(undefined)).toBe(false);
  });
});

describe("paste queue", () => {
  function deferred<T>() {
    let resolve!: (value: T) => void;
    const promise = new Promise<T>((done) => (resolve = done));
    return { promise, resolve };
  }

  it("delivers pastes in the order asked, with later keys behind them", async () => {
    const queue = new PasteQueue();
    const log: string[] = [];
    const slow = deferred<string>();
    const deliver = (value: string) => void log.push(value);
    queue.perform(() => log.push("before"));
    queue.submit(slow.promise, () => true, deliver, vi.fn());
    queue.submit(Promise.resolve("fast"), () => true, deliver, vi.fn());
    queue.perform(() => log.push("key"));
    await settle();
    expect(log).toEqual(["before"]);
    slow.resolve("slow");
    await settle();
    expect(log).toEqual(["before", "slow", "fast", "key"]);
    queue.perform(() => log.push("idle"));
    expect(log.at(-1)).toBe("idle");
  });

  it("a reset discards what waited, and new keys do not wait for it", async () => {
    const queue = new PasteQueue();
    const slow = deferred<string>();
    const deliver = vi.fn();
    const key = vi.fn();
    const discarded = vi.fn();
    queue.submit(slow.promise, () => true, deliver, vi.fn());
    queue.perform(key, discarded);
    queue.reset();
    const next = vi.fn();
    queue.perform(next);
    expect(next).toHaveBeenCalledOnce();
    slow.resolve("late");
    await settle();
    expect(deliver).not.toHaveBeenCalled();
    expect(key).not.toHaveBeenCalled();
    expect(discarded).toHaveBeenCalledOnce();
  });

  it("reports a failed read unless its target is gone, and keeps going", async () => {
    const queue = new PasteQueue();
    const failed = vi.fn();
    const key = vi.fn();
    queue.submit(Promise.reject(new Error("denied")), () => true, vi.fn(), failed);
    queue.submit(Promise.reject(new Error("gone")), () => false, vi.fn(), failed);
    queue.submit(
      Promise.resolve(1),
      () => true,
      () => Promise.reject(new Error("send")),
      failed,
    );
    queue.perform(key);
    await settle();
    expect(failed.mock.calls.map(([error]) => error.message)).toEqual(["denied"]);
    expect(key).toHaveBeenCalledOnce();
  });
});
