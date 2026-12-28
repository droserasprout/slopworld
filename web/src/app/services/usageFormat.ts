//! Usage figures as the readout shows them. The daemon sends
//! spent amounts; "left" is worked out here, floored at zero since a window can be
//! spent past its limit.

import type { UsageRow, UsageSnapshot, UsageWindow } from "../../protocol/gen/slopworld_pb";

/** Age past which a row is stale when the daemon gives no per-provider status. */
const STALE_AFTER_MS = 150_000;

/** What a row shows when the daemon has sent no figure: neither a spent "0" nor an off "-". */
export const UNSAID = "...";

const money = (value: number) => (value >= 10 ? `$${Math.round(value)}` : `$${value.toFixed(2)}`);
const exact = (value: number) => `$${value.toFixed(2)}`;
const isMoney = (window: UsageWindow) => window.unit === "usd" && window.amount !== undefined;
const left = (window: UsageWindow) => Math.max(0, 100 - window.pct);

/** Percent of the window shown: spent, or left (the default). */
export function shownPercent(window: UsageWindow, spent: boolean): number {
  return spent ? window.pct : left(window);
}

/** The short figure beside a row's icon. */
export function chipText(window: UsageWindow | undefined, spent: boolean): string {
  if (!window) return UNSAID;
  if (!isMoney(window)) return `${Math.round(shownPercent(window, spent))}%`;
  if (spent) return money(window.amount!);
  // Without a limit, only a percentage can say "left".
  if (window.limit === undefined || window.limit < 0) return `${Math.round(left(window))}%`;
  return money(Math.max(0, window.limit - window.amount!));
}

/** The amount line for money windows, without the name. */
export function amountText(window: UsageWindow, spent: boolean): string | undefined {
  if (!isMoney(window)) return undefined;
  const limit = window.limit !== undefined && window.limit >= 0 ? window.limit : undefined;
  if (spent)
    return limit === undefined ? `${exact(window.amount!)} spent` : `${exact(window.amount!)} spent of ${exact(limit)}`;
  if (limit === undefined) return undefined;
  return `${exact(Math.max(0, limit - window.amount!))} left of ${exact(limit)}`;
}

/** A countdown to a reset hours out does not need its seconds. */
export function span(seconds: number): string {
  const s = Math.max(0, Math.floor(seconds));
  if (s > 86_400) return `${Math.floor(s / 86_400)}d ${Math.floor((s % 86_400) / 3600)}h`;
  if (s >= 3600) return `${Math.floor(s / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
  if (s >= 60) return `${Math.floor(s / 60)}m`;
  return `${s}s`;
}

/** When the provider last answered for this row, in epoch ms, or 0 when never. */
function fetchedAt(snapshot: UsageSnapshot, row: UsageRow): number {
  return Number(snapshot.sourceFetchedMs[row.source] ?? snapshot.fetchedMs);
}

export function resetDeadline(snapshot: UsageSnapshot, row: UsageRow): number | undefined {
  const fetched = fetchedAt(snapshot, row);
  const reset = row.window?.resetsIn;
  if (fetched <= 0 || reset === undefined) return undefined;
  return fetched + Number(reset) * 1000;
}

/** "Resets in 4h 12m", "Resets any moment", or nothing when the window has no reset. */
export function resetText(snapshot: UsageSnapshot, row: UsageRow, now: number): string | undefined {
  const deadline = resetDeadline(snapshot, row);
  if (deadline === undefined) return undefined;
  const seconds = Math.floor((deadline - now) / 1000);
  return seconds > 0 ? `Resets in ${span(seconds)}` : "Resets any moment";
}

/**
 * A row is stale when the daemon marks it or its provider failed. Without a failure
 * report it is stale once it has missed a poll: older than twice its provider's poll
 * interval (Anthropic never polls under five minutes), and never sooner than
 * 150 s, which is also the whole rule for a daemon that sends no intervals.
 */
export function rowStale(snapshot: UsageSnapshot, row: UsageRow, now: number): boolean {
  if (row.stale || snapshot.failedSources.includes(row.source)) return true;
  const fetched = fetchedAt(snapshot, row);
  const interval = Number(snapshot.sourcePollSecs[row.source] ?? 0) * 1000;
  return snapshot.failedSources.length === 0 && fetched > 0 && now - fetched > Math.max(STALE_AFTER_MS, 2 * interval);
}

/**
 * "You're here": the share of the row's window already gone, as the bar's percent, read
 * left to right like a date in both modes. Unknown without the window's length and reset.
 */
export function windowTick(snapshot: UsageSnapshot, row: UsageRow, now: number): number | undefined {
  const period = Number(row.window?.periodSecs ?? 0) * 1000;
  const deadline = resetDeadline(snapshot, row);
  if (period <= 0 || deadline === undefined) return undefined;
  return (1 - Math.min(1, Math.max(0, (deadline - now) / period))) * 100;
}

/** Why a row's figure can't be trusted: nothing heard yet, or the last poll failed. */
export function rowProblem(snapshot: UsageSnapshot, row: UsageRow): string | undefined {
  if (!row.window) return "Nothing heard yet";
  if ((row.stale || snapshot.failedSources.includes(row.source)) && snapshot.error) {
    return `Last poll failed: ${snapshot.error}`;
  }
  return undefined;
}

/** The row's plan and refresh age; the chip's tooltip repeats them per row. */
export function statusLines(snapshot: UsageSnapshot, row: UsageRow, now: number): string[] {
  const lines: string[] = [];
  const problem = rowProblem(snapshot, row);
  if (problem) lines.push(problem);
  const plan = snapshot.sourcePlan[row.source];
  if (plan) lines.push(`Plan: ${plan}`);
  const fetched = fetchedAt(snapshot, row);
  if (row.window && fetched > 0) lines.push(`Refreshed ${span((now - fetched) / 1000)} ago`);
  return lines;
}

/** The card's footer: the accounts' plans, in row order, and the newest refresh. */
export function footerText(snapshot: UsageSnapshot, now: number): string {
  const fetched = Math.max(Number(snapshot.fetchedMs), ...Object.values(snapshot.sourceFetchedMs).map(Number));
  const plans = [...new Set(snapshot.rows.map((row) => snapshot.sourcePlan[row.source]))].filter(Boolean);
  const plan = plans.length > 0 && `${plans.length > 1 ? "Plans" : "Plan"}: ${plans.join(", ")}`;
  return [plan, fetched > 0 && `Refreshed ${span((now - fetched) / 1000)} ago`].filter(Boolean).join(" · ");
}

/** Severity of a window by how much is spent, for the bar's color. */
export function usageTone(window: UsageWindow): "ok" | "warn" | "danger" {
  if (window.pct >= 90) return "danger";
  if (window.pct >= 70) return "warn";
  return "ok";
}
