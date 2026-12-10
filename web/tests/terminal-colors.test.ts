import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import { bindTerminalColors } from "../src/app/terminalColors";
import { Value } from "../src/hub/value";
import { terminalPalette } from "../src/ui/themes/themes";

const packed = ([r, g, b]: readonly [number, number, number]) => r * 65536 + g * 256 + b;

describe("terminal colors report", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("reports on connect and on change from the focused window only", () => {
    let focused = true;
    let focus = () => {};
    let connect = () => {};
    vi.stubGlobal("document", { hasFocus: () => focused });
    vi.stubGlobal("window", { addEventListener: (_kind: string, listener: () => void) => (focus = listener) });
    const layers = new Value<{ shared: Record<string, unknown>; device: object }>({ shared: {}, device: {} });
    const send = vi.fn(() => true);
    const hub = { send, onConnected: (listener: () => void) => (connect = listener) };
    bindTerminalColors({ hub, services: { preferences: { layers } } } as unknown as AppContext);

    connect();
    const { fg, bg } = terminalPalette({}, "dark").theme;
    expect(send.mock.calls).toEqual([
      [{ case: "terminalColors", value: { foreground: packed(fg), background: packed(bg) } }],
    ]);
    layers.set({ shared: {}, device: { uiScale: 1 } });
    expect(send).toHaveBeenCalledTimes(1);

    focused = false;
    layers.set({ shared: { terminalTheme: "solarized-light" }, device: {} });
    expect(send).toHaveBeenCalledTimes(1);
    focused = true;
    focus();
    expect(send).toHaveBeenLastCalledWith({
      case: "terminalColors",
      value: { foreground: 0x586e75, background: 0xfdf6e3 },
    });
    expect(send).toHaveBeenCalledTimes(2);
  });
});
