//! Browser-side request timing. Each daemon request's wall time is kept beside the daemon's
//! `Server-Timing` split (lock, reload, body, app, total). The gap between the two is the
//! network plus time queued in the browser for a connection: six per origin over HTTP/1.1,
//! shared with the WebSocket and any radio stream.
//!
//! On in development builds, or in any build with `localStorage["slopworld.requestTiming"] = "1"`.
//! Inspect it from the console with `slopRequests.summary()`; slow requests warn as they finish.
//! A fetch that was aborted or failed before its body arrived is kept too, with status 0 and
//! its `outcome`, since the longest requests are the ones callers give up on.

const STORAGE_KEY = "slopworld.requestTiming";
const LIMIT = 500;
export const SLOW_REQUEST_MS = 1000;

export interface RequestTiming {
  method: string;
  route: string;
  /** HTTP status; 0 when no complete reply arrived. */
  status: number;
  /** Set when no complete reply arrived: the caller aborted, or the network failed. */
  outcome?: RequestOutcome;
  /** Wall time from `fetch` to the last body byte, or to the abort or failure. */
  clientMs: number;
  /** The daemon's phases in milliseconds; empty when the reply carried none. */
  server: Record<string, number>;
}

export type RequestOutcome = "aborted" | "failed";

export interface RouteSummary {
  route: string;
  count: number;
  p50: number;
  p95: number;
  max: number;
  /** Daemon total at p95, when replies carried it. */
  serverP95?: number;
  /** Session boundary wait at p95. */
  lockP95?: number;
  /** Client time minus daemon time at p95: network and browser queueing. */
  gapP95?: number;
}

/** Parse `name;dur=ms` metrics, ignoring descriptions and malformed entries. */
export function parseServerTiming(header: string | null): Record<string, number> {
  const metrics: Record<string, number> = {};
  for (const metric of (header ?? "").split(",")) {
    const [name, ...params] = metric.trim().split(";");
    if (!name) continue;
    for (const param of params) {
      const [key, value] = param.trim().split("=");
      const duration = Number(value);
      if (key === "dur" && value !== undefined && value !== "" && Number.isFinite(duration)) {
        metrics[name] = duration;
      }
    }
  }
  return metrics;
}

function percentile(values: number[], rank: number): number {
  const sorted = [...values].sort((a, b) => a - b);
  if (sorted.length === 0) return 0;
  return sorted[Math.min(sorted.length - 1, Math.round(((sorted.length - 1) * rank) / 100))]!;
}

function round(value: number): number {
  return Math.round(value * 10) / 10;
}

export class RequestLog {
  readonly entries: RequestTiming[] = [];

  record(entry: RequestTiming): void {
    this.entries.push(entry);
    if (this.entries.length > LIMIT) this.entries.splice(0, this.entries.length - LIMIT);
  }

  clear(): void {
    this.entries.length = 0;
  }

  /** Per method and route, slowest p95 first. */
  summary(): RouteSummary[] {
    const groups = new Map<string, RequestTiming[]>();
    for (const entry of this.entries) {
      const key = `${entry.method} ${entry.route}`;
      groups.set(key, [...(groups.get(key) ?? []), entry]);
    }
    const rows: RouteSummary[] = [];
    for (const [route, entries] of groups) {
      const client = entries.map((entry) => entry.clientMs);
      const row: RouteSummary = {
        route,
        count: entries.length,
        p50: round(percentile(client, 50)),
        p95: round(percentile(client, 95)),
        max: round(Math.max(...client)),
      };
      const timed = entries.filter((entry) => entry.server.total !== undefined);
      if (timed.length > 0) {
        row.serverP95 = round(
          percentile(
            timed.map((entry) => entry.server.total!),
            95,
          ),
        );
        row.lockP95 = round(
          percentile(
            timed.map((entry) => entry.server.lock ?? 0),
            95,
          ),
        );
        row.gapP95 = round(
          percentile(
            timed.map((entry) => entry.clientMs - entry.server.total!),
            95,
          ),
        );
      }
      rows.push(row);
    }
    return rows.sort((a, b) => b.p95 - a.p95);
  }
}

export const requestLog = new RequestLog();

let enabled: boolean | undefined;

export function requestTimingEnabled(): boolean {
  if (enabled === undefined) {
    let opted = false;
    try {
      opted = globalThis.localStorage?.getItem(STORAGE_KEY) === "1";
    } catch {
      // Storage can be unavailable in private modes.
    }
    enabled = import.meta.env.DEV || opted;
    if (enabled) Object.assign(globalThis, { slopRequests: requestLog });
  }
  return enabled;
}

/** Strip the query; the route is enough to group and the query may hold paths. */
export function routeOf(path: string): string {
  return path.split("?", 1)[0]!;
}

/** Record a finished request: its response, or how it ended without a complete one. */
export function recordRequest(
  method: string,
  path: string,
  startedAt: number,
  reply: Response | RequestOutcome,
): void {
  const response = typeof reply === "string" ? undefined : reply;
  const entry: RequestTiming = {
    method,
    route: routeOf(path),
    status: response?.status ?? 0,
    clientMs: performance.now() - startedAt,
    server: parseServerTiming(response?.headers.get("server-timing") ?? null),
  };
  if (typeof reply === "string") entry.outcome = reply;
  requestLog.record(entry);
  if (entry.clientMs >= SLOW_REQUEST_MS) {
    const server = Object.entries(entry.server)
      .map(([name, ms]) => `${name}=${ms.toFixed(1)}`)
      .join(" ");
    const verb = entry.outcome ? `${entry.outcome} request` : "slow request";
    console.warn(
      `${verb} ${method} ${entry.route}: ${entry.clientMs.toFixed(0)} ms (${server || "no Server-Timing"})`,
    );
  }
}

/** Tests reset the cached opt-in. */
export function resetRequestTimingForTests(): void {
  enabled = undefined;
}
