import { describe, expect, it, vi } from "vitest";
import { type Command, CommandRegistry, chordOf, normalizeChord, shortcutLabel } from "../src/workspace/commands";

const press = (code: string, key: string, mods: Partial<KeyboardEvent> = {}) =>
  chordOf({ code, key, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods } as KeyboardEvent);

describe("key chords", () => {
  it("names letters, digits and punctuation by position, whatever the layout types", () => {
    expect(press("KeyZ", "я", { altKey: true })).toBe("Alt+Z");
    expect(press("Digit1", "!", { shiftKey: true })).toBe("Shift+1");
    const keys = {
      Backquote: "`",
      Minus: "-",
      Equal: "=",
      BracketLeft: "[",
      BracketRight: "]",
      Backslash: "\\",
      Semicolon: ";",
      Quote: "'",
      Comma: ",",
      Period: ".",
      Slash: "/",
      Space: "Space",
    };
    for (const [code, name] of Object.entries(keys)) expect(press(code, "ж")).toBe(name);
  });

  it("names other keys by what they do", () => {
    expect(press("F24", "F24")).toBe("F24");
    expect(press("ArrowUp", "ArrowUp", { ctrlKey: true })).toBe("Ctrl+Up");
    expect(press("NumpadEnter", "Enter")).toBe("Enter");
    expect(press("IntlBackslash", "<")).toBe("<");
    expect(press("IntlRo", "ro")).toBe("ro");
  });

  it("is no chord while only modifiers are down", () => {
    for (const key of ["Control", "Alt", "Shift", "Meta"])
      for (const side of ["Left", "Right"]) expect(press(key + side, key)).toBeNull();
  });

  it("orders modifiers and accepts other spellings", () => {
    expect(press("KeyA", "a", { metaKey: true, shiftKey: true, altKey: true, ctrlKey: true })).toBe(
      normalizeChord("meta+Shift+ALT+control+a"),
    );
    expect(normalizeChord(" shift + F2 ")).toBe("Shift+F2");
    expect(shortcutLabel("ctrl+PageDown")).toBe("Ctrl+PgDn");
    expect(shortcutLabel("")).toBe("");
  });
});

describe("the plus key", () => {
  it.each([
    ["Ctrl++", "Ctrl++"],
    ["shift+ctrl + +", "Ctrl+Shift++"],
    ["+", "+"],
  ])("%s is a chord of its own", (typed, chord) => {
    expect(normalizeChord(typed)).toBe(chord);
    expect(shortcutLabel(typed)).toBe(chord);
  });

  it("does not turn an unfinished chord into one", () => {
    expect(normalizeChord("Ctrl+")).toBe("Ctrl");
  });

  it("runs a command bound to it on the keypad", () => {
    const registry = new CommandRegistry();
    registry.register({ id: "zoom", title: "Zoom", keys: ["Ctrl++"], run: () => {} });
    const press = { key: "+", code: "NumpadAdd", ctrlKey: true } as KeyboardEvent;
    expect(registry.resolve(chordOf(press)!)?.id).toBe("zoom");
  });
});

describe("command registry", () => {
  const command = (id: string, extra: Partial<Command> = {}): Command => ({ id, title: id, run: vi.fn(), ...extra });

  it("gives a chord to the first enabled command bound to it", () => {
    const registry = new CommandRegistry();
    registry.registerAll([command("off", { keys: ["F2"], enabled: () => false }), command("on", { keys: ["F2"] })]);
    expect(registry.resolve("F2")?.id).toBe("on");
    expect(registry.resolve("F3")).toBeNull();
  });

  it("runs only known, enabled commands", () => {
    const registry = new CommandRegistry();
    const off = command("off", { enabled: () => false });
    const on = command("on");
    registry.registerAll([off, on]);
    expect([registry.run("off"), registry.run("on"), registry.run("missing")]).toEqual([false, true, false]);
    expect(off.run).not.toHaveBeenCalled();
    expect(on.run).toHaveBeenCalledOnce();
  });

  it("a late unregister leaves the command that replaced it", () => {
    const registry = new CommandRegistry();
    const changed = vi.fn();
    const stop = registry.subscribe(changed);
    const off = registry.register(command("a"));
    const replacement = command("a");
    const offReplacement = registry.register(replacement);
    off();
    expect(registry.list()[0]).toBe(replacement);
    expect(changed).toHaveBeenCalledTimes(2);
    offReplacement();
    expect(registry.list()).toEqual([]);
    expect(changed).toHaveBeenCalledTimes(3);
    stop();
    registry.register(command("b"));
    expect(changed).toHaveBeenCalledTimes(3);
  });
});
