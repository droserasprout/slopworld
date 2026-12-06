import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import { Value } from "../src/hub/value";
import { routeUrl } from "../src/protocol/rpc";
import { routeGlobalKey } from "../src/ui/keyRouting";
import { openDialog } from "../src/ui/kit/overlay";
import { CommandRegistry, chordOf, normalizeChord } from "../src/workspace/commands";

const key = (code: string, key: string, mods: Partial<KeyboardEvent> = {}) =>
  ({ code, key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods }) as KeyboardEvent;

describe("commands", () => {
  it("builds layout-independent chords", () => {
    expect(chordOf(key("Backquote", "`", { ctrlKey: true }))).toBe("Ctrl+`");
    expect(chordOf(key("KeyZ", "я", { altKey: true }))).toBe("Alt+Z");
    expect(chordOf(key("ArrowLeft", "ArrowLeft", { altKey: true, shiftKey: true }))).toBe("Alt+Shift+Left");
    expect(chordOf(key("ShiftLeft", "Shift", { shiftKey: true }))).toBeNull();
    expect(normalizeChord("shift+ctrl+p")).toBe("Ctrl+Shift+P");
  });

  it("resolves only enabled commands and honours overrides", () => {
    const registry = new CommandRegistry();
    let ran = "";
    let enabled = false;
    registry.register({ id: "a", title: "A", keys: ["F2"], enabled: () => enabled, run: () => (ran = "a") });
    registry.register({ id: "b", title: "B", keys: ["F3"], run: () => (ran = "b") });
    expect(registry.resolve("F2")).toBeNull();
    enabled = true;
    registry.resolve("F2")?.run();
    expect(ran).toBe("a");
    registry.setOverrides({ b: ["ctrl+k"], a: [] });
    expect(registry.resolve("F2")).toBeNull();
    expect(registry.resolve("F3")).toBeNull();
    expect(registry.resolve("Ctrl+K")?.id).toBe("b");
  });

  it("fills route parameters and skips empty query values", () => {
    expect(routeUrl("/api/sessions/:name/stop", { name: "a b" })).toBe("/api/sessions/a%20b/stop");
    expect(routeUrl("/api/read", undefined, { path: "x/y", line: 3, skip: undefined })).toBe(
      "/api/read?path=x%2Fy&line=3",
    );
    expect(() => routeUrl("/api/sessions/:name", {})).toThrow();
  });
});

describe("global key routing", () => {
  afterEach(() => vi.unstubAllGlobals());

  function setup() {
    vi.stubGlobal("HTMLElement", class {});
    const commands = new CommandRegistry();
    const ran: string[] = [];
    commands.register({ id: "pane.focus.up", title: "Focus up", keys: ["Alt+Shift+Up"], run: () => ran.push("up") });
    commands.register({ id: "workspace.palette", title: "Palette", keys: ["Ctrl+`"], run: () => ran.push("palette") });
    const app = { commands, workspace: { paletteOpen: new Value(false) } } as unknown as AppContext;
    return { app, ran };
  }

  it("routes chords to commands and leaves unbound keys alone", () => {
    const { app, ran } = setup();
    routeGlobalKey(app, key("ArrowUp", "ArrowUp", { altKey: true, shiftKey: true }))?.run();
    expect(ran).toEqual(["up"]);
    expect(routeGlobalKey(app, key("KeyB", "b", { ctrlKey: true }))).toBeNull();
  });

  it("suspends every global chord, the palette included, while a modal dialog is open", () => {
    const { app } = setup();
    const close = openDialog("Remove session x?", () => null as never);
    try {
      expect(routeGlobalKey(app, key("ArrowUp", "ArrowUp", { altKey: true, shiftKey: true }))).toBeNull();
      expect(routeGlobalKey(app, key("Backquote", "`", { ctrlKey: true }))).toBeNull();
    } finally {
      close();
    }
    expect(routeGlobalKey(app, key("Backquote", "`", { ctrlKey: true }))).not.toBeNull();
  });

  it("keeps only the palette toggle while the palette is open", () => {
    const { app } = setup();
    app.workspace.paletteOpen.set(true);
    expect(routeGlobalKey(app, key("ArrowUp", "ArrowUp", { altKey: true, shiftKey: true }))).toBeNull();
    expect(routeGlobalKey(app, key("Backquote", "`", { ctrlKey: true }))).not.toBeNull();
  });
});
