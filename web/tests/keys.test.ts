import { describe, expect, it } from "vitest";
import { type KeyChord, mapKey } from "../src/terminal/keys";

const chord = (key: string, code: string, mods: Partial<KeyChord> = {}): KeyChord => ({
  key,
  code,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  metaKey: false,
  ...mods,
});

describe("mapKey", () => {
  it("names navigation and editing keys", () => {
    expect(mapKey(chord("ArrowUp", "ArrowUp"), false)).toBe("Up");
    expect(mapKey(chord("Backspace", "Backspace", { ctrlKey: true }), false)).toBe("C-BSpace");
    expect(mapKey(chord("PageDown", "PageDown"), false)).toBe("NPage");
  });

  it("keeps Shift on navigation only for alternate-screen apps", () => {
    expect(mapKey(chord("ArrowLeft", "ArrowLeft", { shiftKey: true }), false)).toBe("Left");
    expect(mapKey(chord("ArrowLeft", "ArrowLeft", { shiftKey: true }), true)).toBe("S-Left");
  });

  it("uses unshifted letter identity for Ctrl and Alt chords", () => {
    expect(mapKey(chord("C", "KeyC", { ctrlKey: true, shiftKey: false }), false)).toBe("C-c");
    expect(mapKey(chord("X", "KeyX", { altKey: true, shiftKey: true }), false)).toBe("M-x");
  });

  it("leaves plain text and clipboard chords to the input element", () => {
    expect(mapKey(chord("a", "KeyA"), false)).toBeNull();
    expect(mapKey(chord("v", "KeyV", { ctrlKey: true }), false)).toBeNull();
  });

  it("uses Shift as a workspace bypass for function keys and Alt digits", () => {
    expect(mapKey(chord("F12", "F12", { shiftKey: true, ctrlKey: true, altKey: true }), true)).toBe("C-M-F12");
    expect(mapKey(chord("!", "Digit1", { shiftKey: true, altKey: true }), false)).toBe("M-1");
  });

  it("encodes Shift+Tab and Shift+Enter", () => {
    expect(mapKey(chord("Tab", "Tab", { shiftKey: true }), false)).toBe("BTab");
    expect(mapKey(chord("Enter", "Enter", { shiftKey: true }), false)).toBe("S-Enter");
  });

  it("sends Alt+Enter and Alt+Escape with ESC first, and Ctrl+/ as C-_", () => {
    expect(mapKey(chord("Enter", "Enter", { altKey: true }), false)).toBe("M-Enter");
    expect(mapKey(chord("Escape", "Escape", { altKey: true }), false)).toBe("M-Escape");
    expect(mapKey(chord("Enter", "Enter", { ctrlKey: true }), false)).toBe("Enter");
    expect(mapKey(chord("/", "Slash", { ctrlKey: true }), false)).toBe("C-_");
  });
});
