import { describe, expect, it } from "vitest";
import { isTabbable, trapTarget } from "../src/ui/kit/focusTrap";

const probe = (options: { tabIndex?: number; disabled?: boolean; hidden?: boolean; inert?: boolean } = {}) => ({
  tabIndex: options.tabIndex ?? 0,
  offsetParent: options.hidden ? null : ({} as Element),
  matches: (selector: string) => selector === ":disabled" && !!options.disabled,
  closest: (selector: string) => (selector === "[inert]" && options.inert ? ({} as Element) : null),
});

describe("dialog tab trap", () => {
  it("leaves out what Tab skips: tabindex=-1 (close cross, inactive tabs), disabled, hidden, inert", () => {
    expect(isTabbable(probe())).toBe(true);
    expect(isTabbable(probe({ tabIndex: -1 }))).toBe(false);
    expect(isTabbable(probe({ disabled: true }))).toBe(false);
    expect(isTabbable(probe({ hidden: true }))).toBe(false);
    expect(isTabbable(probe({ inert: true }))).toBe(false);
  });

  it("wraps Shift+Tab from the first field to the last instead of letting focus leave", () => {
    // Title cross (tabindex=-1) is no longer counted, so the first field is index 0.
    expect(trapTarget(3, 0, true)).toBe(2);
    expect(trapTarget(3, -1, true)).toBe(2);
  });

  it("wraps Tab from the last field to the first", () => {
    expect(trapTarget(3, 2, false)).toBe(0);
    expect(trapTarget(3, -1, false)).toBe(0);
  });

  it("lets the browser move focus between inner fields", () => {
    expect(trapTarget(3, 1, true)).toBeNull();
    expect(trapTarget(3, 1, false)).toBeNull();
    expect(trapTarget(3, 0, false)).toBeNull();
    expect(trapTarget(0, -1, true)).toBeNull();
  });
});
