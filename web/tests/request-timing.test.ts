import { afterEach, describe, expect, it, vi } from "vitest";
import {
  parseServerTiming,
  RequestLog,
  recordRequest,
  requestLog,
  requestTimingEnabled,
  resetRequestTimingForTests,
  routeOf,
  SLOW_REQUEST_MS,
} from "../src/transport/requestTiming";

afterEach(() => {
  requestLog.clear();
  resetRequestTimingForTests();
  vi.restoreAllMocks();
});

describe("request timing", () => {
  it("parses the daemon's Server-Timing phases and skips malformed metrics", () => {
    expect(parseServerTiming('lock;dur=1.5, reload;desc="x";dur=0.25, app;dur=bad, total;dur=3, ;dur=9')).toEqual({
      lock: 1.5,
      reload: 0.25,
      total: 3,
    });
    expect(parseServerTiming(null)).toEqual({});
  });

  it("groups by method and route without the query", () => {
    expect(routeOf("/api/git?path=%2Fsecret")).toBe("/api/git");
    const log = new RequestLog();
    for (const clientMs of [10, 20, 30, 400]) {
      log.record({ method: "GET", route: "/api/git", status: 200, clientMs, server: { total: clientMs - 5, lock: 1 } });
    }
    log.record({ method: "GET", route: "/api/tasks", status: 200, clientMs: 2, server: {} });
    const [git, tasks] = log.summary();
    expect(git).toMatchObject({ route: "GET /api/git", count: 4, p50: 30, p95: 400, max: 400, gapP95: 5, lockP95: 1 });
    expect(tasks).toEqual({ route: "GET /api/tasks", count: 1, p50: 2, p95: 2, max: 2 });
  });

  it("keeps a bounded window", () => {
    const log = new RequestLog();
    for (let index = 0; index < 600; index++) {
      log.record({ method: "GET", route: `/r/${index}`, status: 200, clientMs: 1, server: {} });
    }
    expect(log.entries).toHaveLength(500);
    expect(log.entries[0]!.route).toBe("/r/100");
  });

  it("warns about slow requests with their server split", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    vi.spyOn(performance, "now").mockReturnValue(SLOW_REQUEST_MS + 100);
    const response = new Response(null, { status: 200, headers: { "server-timing": "lock;dur=900, total;dur=950" } });
    recordRequest("POST", "/api/git", 0, response);
    expect(requestLog.entries.at(-1)).toMatchObject({ route: "/api/git", clientMs: SLOW_REQUEST_MS + 100 });
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("lock=900.0 total=950.0"));
  });

  it("keeps aborted and failed requests with status 0 and warns when they were slow", () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    vi.spyOn(performance, "now").mockReturnValue(SLOW_REQUEST_MS + 100);
    recordRequest("GET", "/api/files?path=x", 0, "aborted");
    recordRequest("POST", "/api/git", SLOW_REQUEST_MS, "failed");
    expect(requestLog.entries).toEqual([
      {
        method: "GET",
        route: "/api/files",
        status: 0,
        outcome: "aborted",
        clientMs: SLOW_REQUEST_MS + 100,
        server: {},
      },
      { method: "POST", route: "/api/git", status: 0, outcome: "failed", clientMs: 100, server: {} },
    ]);
    expect(warn).toHaveBeenCalledOnce();
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("aborted request GET /api/files"));
  });

  it("is on in development builds and exposes the log to the console", () => {
    expect(requestTimingEnabled()).toBe(import.meta.env.DEV);
    if (import.meta.env.DEV) expect((globalThis as { slopRequests?: unknown }).slopRequests).toBe(requestLog);
  });
});
