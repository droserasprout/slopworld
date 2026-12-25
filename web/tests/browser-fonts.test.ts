import { afterEach, describe, expect, it, vi } from "vitest";
import { browserFontFallbacks, defaultTerminalSize, fontStack, terminalFontSpec } from "../src/platform/fonts";

afterEach(() => vi.unstubAllGlobals());

const primary = { hash: "a".repeat(64), coverage: [[0x20, 0x7e]] };
const fallback = { family: "Noto Color Emoji", hash: "b".repeat(64), coverage: [[0x1f600, 0x1f600]] };
const alias = (font: { hash: string; family?: string }) =>
  `slop-${font.family?.includes("Emoji") ? "emoji-" : ""}${font.hash}`;

it("registers the daemon's ordered coverage and eagerly loads only the primary font", async () => {
  const add = vi.fn();
  const load = vi.fn();
  class Face {
    status = "unloaded";
    constructor(
      public family: string,
      public source: string,
      public descriptors: FontFaceDescriptors,
    ) {}
    async load() {
      load(this.family);
      this.status = "loaded";
      return this;
    }
  }
  const get = vi.fn().mockResolvedValue(Response.json({ faces: [primary, fallback] }));
  vi.stubGlobal("FontFace", Face);
  vi.stubGlobal("document", { fonts: { add } });
  vi.stubGlobal("fetch", get);

  const chain = await browserFontFallbacks("Selected Font", 1);
  expect(get).toHaveBeenCalledWith("api/fonts?family=Selected+Font", {
    headers: { "content-type": "application/x-protobuf" },
    credentials: "same-origin",
    redirect: "error",
  });
  expect(chain).toEqual([alias(primary), alias(fallback)]);
  expect(load.mock.calls).toEqual([[alias(primary)]]);
  expect(add.mock.calls[1]?.[0]).toMatchObject({
    source: `url("api/fonts/${fallback.hash}")`,
    descriptors: { unicodeRange: "U+1f600" },
  });
  const spec = terminalFontSpec(14, [...chain, "Selected Font"]);
  expect(spec.family).toMatch(new RegExp(`^"${alias(primary)}", "Selected Font"`));
  // The daemon's emoji face leads emoji presentation; its alias keeps that role.
  expect(alias(fallback)).toBe(`slop-emoji-${fallback.hash}`);
  expect(spec.emoji).toMatch(new RegExp(`^"${alias(fallback)}", "Noto Color Emoji", "${alias(primary)}"`));
});

it("drops a stale catalog and retries an unavailable catalog after reconnect", async () => {
  const add = vi.fn();
  vi.stubGlobal("document", { fonts: { add } });
  let complete!: (reply: Response) => void;
  const get = vi
    .fn()
    .mockImplementationOnce(
      () =>
        new Promise<Response>((resolve) => {
          complete = resolve;
        }),
    )
    .mockResolvedValueOnce(new Response(null, { status: 503 }))
    .mockResolvedValueOnce(Response.json({ faces: [] }));
  vi.stubGlobal("fetch", get);

  const stale = browserFontFallbacks("Old family", 2);
  expect(await browserFontFallbacks("New family", 3)).toEqual([]);
  complete(Response.json({ faces: [primary] }));
  expect(await stale).toEqual([]);
  expect(await browserFontFallbacks("New family", 3)).toEqual([]);
  expect(get).toHaveBeenCalledTimes(3);
  expect(add).not.toHaveBeenCalled();
});

// Emoji fonts carry 0-9, so ahead of the generic family they draw digits while a text face loads.
it("puts emoji families after the generic ones", () => {
  const emoji = alias(fallback);
  expect(fontStack([alias(primary), emoji, "Inter"], "system-ui", "sans-serif")).toBe(
    `"${alias(primary)}", "Inter", system-ui, sans-serif, "${emoji}"`,
  );
  expect(terminalFontSpec(14, ["Mono", emoji]).family).toMatch(
    new RegExp(`^"Mono", .*, monospace, "${emoji}", "Noto Color Emoji"$`),
  );
});

describe("default terminal size", () => {
  it("is three quarters of the browser's default size, 12 when unknown", () => {
    expect(defaultTerminalSize(16)).toBe(12);
    expect(defaultTerminalSize(20)).toBe(15);
    expect(defaultTerminalSize(0)).toBe(12);
    expect(defaultTerminalSize(100)).toBe(40);
  });
});
