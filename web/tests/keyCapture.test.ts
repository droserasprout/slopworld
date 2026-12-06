import { describe, expect, it } from "vitest";
import { captureKey } from "../src/views/settings/keyCapture";

const press = (code: string, key: string, modifiers: Partial<KeyboardEvent> = {}) =>
  captureKey({ code, key, ...modifiers } as KeyboardEvent);

describe("shortcut capture", () => {
  it("waits for a key after a modifier and keeps the physical letter key", () => {
    expect(press("ShiftLeft", "Shift", { shiftKey: true })).toBeUndefined();
    expect(press("KeyP", "ф", { shiftKey: true, ctrlKey: true })).toBe("Ctrl+Shift+P");
  });

  it("distinguishes cancellation, clearing, and Backspace", () => {
    expect(press("Escape", "Escape")).toBeNull();
    expect(press("Backspace", "Backspace", { ctrlKey: true, shiftKey: true })).toBe("");
    expect(press("Backspace", "Backspace")).toBe("Backspace");
  });

  it("ignores repeated and composing events", () => {
    expect(press("KeyA", "a", { repeat: true })).toBeUndefined();
    expect(press("KeyA", "a", { isComposing: true })).toBeUndefined();
  });
});
