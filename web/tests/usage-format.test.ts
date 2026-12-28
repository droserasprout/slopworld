import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { usageIconGroups, usageIconSlots } from "../src/app/services/usageAppearance";
import {
  amountText,
  chipText,
  footerText,
  resetText,
  rowProblem,
  rowStale,
  span,
  statusLines,
  UNSAID,
  windowTick,
} from "../src/app/services/usageFormat";
import { UsageRowSchema, UsageSnapshotSchema, UsageWindowSchema } from "../src/protocol/gen/slopworld_pb";

const pct = (value: number) =>
  create(UsageWindowSchema, { key: "claude_session", label: "session", pct: value, unit: "pct" });
const usd = (amount: number, limit?: number) =>
  create(UsageWindowSchema, { key: "claude_spend", label: "extra usage", pct: 0, unit: "usd", amount, limit });

describe("usage figures", () => {
  it("shows what is left by default and what is spent on request", () => {
    expect(chipText(pct(27.4), false)).toBe("73%");
    expect(chipText(pct(27.4), true)).toBe("27%");
    expect(chipText(pct(120), false)).toBe("0%");
    expect(chipText(undefined, false)).toBe(UNSAID);
  });

  it("rounds money above ten dollars and falls back to percent without a limit", () => {
    expect(chipText(usd(72.97, 270), false)).toBe("$197");
    expect(chipText(usd(2.5, 10), false)).toBe("$7.50");
    expect(chipText(usd(72.97, 270), true)).toBe("$73");
    expect(chipText(usd(3, undefined), false)).toBe("100%");
    expect(amountText(usd(72.97, 270), true)).toBe("$72.97 spent of $270.00");
    expect(amountText(usd(72.97, 270), false)).toBe("$197.03 left of $270.00");
    expect(amountText(pct(10), false)).toBeUndefined();
  });

  it("counts down to the reset from the provider's own fetch time", () => {
    const row = create(UsageRowSchema, {
      key: "claude_session",
      provider: "anthropic",
      source: "anthropic",
      poll: true,
      window: { ...pct(5), resetsIn: 3600n },
    });
    const snapshot = create(UsageSnapshotSchema, {
      fetchedMs: 1n,
      sourceFetchedMs: { anthropic: 1_000_000n },
      rows: [row],
    });
    expect(resetText(snapshot, row, 1_000_000 + 600_000)).toBe("Resets in 50m");
    expect(resetText(snapshot, row, 1_000_000 + 4_000_000)).toBe("Resets any moment");
    expect(span(207 * 86_400 + 5 * 3600 + 59)).toBe("207d 5h");
    expect(span(3 * 3600 + 120)).toBe("3h 2m");
  });

  it("marks failed providers stale and falls back to age without provider status", () => {
    const row = create(UsageRowSchema, {
      key: "claude_session",
      provider: "anthropic",
      source: "anthropic",
      poll: true,
      window: pct(5),
    });
    const failed = create(UsageSnapshotSchema, {
      fetchedMs: 1000n,
      failedSources: ["anthropic"],
      error: "401",
      rows: [row],
    });
    expect(rowStale(failed, row, 2000)).toBe(true);
    expect(statusLines(failed, row, 2000)).toContain("Last poll failed: 401");
    expect(rowProblem(failed, row)).toBe("Last poll failed: 401");
    const old = () => create(UsageSnapshotSchema, { fetchedMs: 1000n, rows: [row] });
    expect(rowStale(old(), row, 1000 + 100_000)).toBe(false);
    expect(rowStale(old(), row, 1000 + 200_000)).toBe(true);
    expect(footerText(old(), 1000 + 120_000)).toBe("Refreshed 2m ago");
  });

  it("waits for a missed poll at the provider's own interval before calling a row stale", () => {
    const row = create(UsageRowSchema, {
      key: "claude_session",
      provider: "anthropic",
      source: "anthropic",
      poll: true,
      window: pct(5),
    });
    // Anthropic polls every 300 s at the fastest: a 4-minute-old figure is current.
    const snapshot = create(UsageSnapshotSchema, {
      fetchedMs: 1000n,
      sourcePollSecs: { anthropic: 300n },
      rows: [row],
    });
    expect(rowStale(snapshot, row, 1000 + 240_000)).toBe(false);
    expect(rowStale(snapshot, row, 1000 + 500_000)).toBe(false);
    expect(rowStale(snapshot, row, 1000 + 601_000)).toBe(true);
    // A fast poller still gets the 150 s floor.
    const fast = create(UsageSnapshotSchema, { fetchedMs: 1000n, sourcePollSecs: { anthropic: 10n }, rows: [row] });
    expect(rowStale(fast, row, 1000 + 100_000)).toBe(false);
    expect(rowStale(fast, row, 1000 + 151_000)).toBe(true);
  });

  it("puts the you're-here tick at the share of the window gone, like a date", () => {
    const fiveHours = 5n * 3600n;
    const row = create(UsageRowSchema, {
      key: "claude_session",
      provider: "anthropic",
      source: "anthropic",
      window: { ...pct(30), resetsIn: 3600n, periodSecs: fiveHours },
    });
    const snapshot = create(UsageSnapshotSchema, { sourceFetchedMs: { anthropic: 1_000_000n }, rows: [row] });
    // One hour of five left: 80% of the window gone.
    expect(windowTick(snapshot, row, 1_000_000)).toBeCloseTo(80);
    expect(windowTick(snapshot, row, 1_000_000 + 7_200_000)).toBe(100);
    const unknown = create(UsageRowSchema, { ...row, window: { ...row.window!, periodSecs: undefined } });
    expect(windowTick(snapshot, unknown, 1_000_000)).toBeUndefined();
  });
});

describe("usage figures for a second account", () => {
  const first = create(UsageRowSchema, {
    key: "claude_session",
    provider: "anthropic",
    source: "anthropic",
    poll: true,
    window: { ...pct(5), resetsIn: 3600n },
  });
  const second = create(UsageRowSchema, {
    key: "claude_session~work",
    provider: "anthropic",
    source: "anthropic~work",
    poll: true,
    window: { ...pct(5), resetsIn: 3600n },
  });

  it("shows its own plan, and the footer each account's", () => {
    const plans = (sourcePlan: Record<string, string>) =>
      create(UsageSnapshotSchema, { rows: [first, second], sourcePlan });
    const both = plans({ anthropic: "max", "anthropic~work": "pro" });
    expect(statusLines(both, first, 0)).toContain("Plan: max");
    expect(statusLines(both, second, 0)).toContain("Plan: pro");
    expect(footerText(both, 0)).toBe("Plans: max, pro");
    const one = plans({ anthropic: "max" });
    expect(statusLines(one, second, 0)).toEqual([]);
    expect(footerText(one, 0)).toBe("Plan: max");
    expect(footerText(plans({ anthropic: "max", "anthropic~work": "max" }), 0)).toBe("Plan: max");
  });

  it("reads its own fetch time and poll interval, not the first account's", () => {
    const snapshot = create(UsageSnapshotSchema, {
      fetchedMs: 2_000_000n,
      sourceFetchedMs: { anthropic: 1_000_000n, "anthropic~work": 2_000_000n },
      sourcePollSecs: { anthropic: 300n, "anthropic~work": 900n },
      rows: [first, second],
    });
    expect(resetText(snapshot, second, 2_000_000 + 600_000)).toBe("Resets in 50m");
    expect(resetText(snapshot, first, 2_000_000 + 600_000)).toBe("Resets in 33m");
    expect(statusLines(snapshot, second, 2_000_000 + 60_000)).toContain("Refreshed 1m ago");
    // 700 s after its own fetch: past the first account's 2 × 300 s, inside its own 2 × 900 s.
    expect(rowStale(snapshot, second, 2_000_000 + 700_000)).toBe(false);
    expect(rowStale(snapshot, first, 1_000_000 + 700_000)).toBe(true);
  });

  it("stays current when only the first account's poll failed", () => {
    const snapshot = create(UsageSnapshotSchema, {
      fetchedMs: 2_000_000n,
      sourceFetchedMs: { anthropic: 1_000_000n, "anthropic~work": 2_000_000n },
      failedSources: ["anthropic"],
      error: "401",
      rows: [first, second],
    });
    expect(rowStale(snapshot, first, 2_000_000)).toBe(true);
    expect(rowStale(snapshot, second, 2_000_000)).toBe(false);
    expect(rowProblem(snapshot, second)).toBeUndefined();
  });
});

describe("usage icons", () => {
  it("gives built-in windows their provider's mark, honors choices and gives others distinct pool icons", () => {
    const slots = usageIconSlots(
      { usageIcons: { claude_week: "briefcase" } },
      ["zz_new", "claude_session"],
      ["aa_other"],
    );
    expect(slots.get("claude_session")).toBe("usage_claude");
    expect(slots.get("claude_week_opus")).toBe("usage_claude");
    expect(slots.get("openai_week")).toBe("usage_openai");
    expect(slots.get("claude_week")).toBe("usage_briefcase");
    // lightbulb first for polled rows, then the next free pool icon.
    expect(slots.get("zz_new")).toBe("usage_lightbulb");
    expect(slots.get("aa_other")).toBe("usage_ruby");
  });
});

describe("usage chips", () => {
  it("puts windows that share an icon in the chip of the first one", () => {
    const slots: Record<string, "usage_claude" | "usage_openai" | undefined> = {
      claude_session: "usage_claude",
      openai_week: "usage_openai",
      claude_week: "usage_claude",
      loose: undefined,
      other: undefined,
    };
    const groups = usageIconGroups(Object.keys(slots), (key) => slots[key]);
    expect(groups).toEqual([
      { slot: "usage_claude", rows: ["claude_session", "claude_week"] },
      { slot: "usage_openai", rows: ["openai_week"] },
      { slot: undefined, rows: ["loose"] },
      { slot: undefined, rows: ["other"] },
    ]);
  });
});
