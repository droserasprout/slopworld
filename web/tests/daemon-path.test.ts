import { describe, expect, it } from "vitest";
import { daemonPath } from "../src/transport/daemonPath";

describe("daemon routes", () => {
  it("resolve below the page's path, not the site root", () => {
    const page = "https://example.org/slopworld/";
    expect(new URL(daemonPath("/api/health"), page).href).toBe("https://example.org/slopworld/api/health");
    expect(new URL(daemonPath("/ws"), page).href).toBe("https://example.org/slopworld/ws");
    expect(new URL(daemonPath("/api/health"), "http://127.0.0.1:7717/").href).toBe("http://127.0.0.1:7717/api/health");
  });
});
