import { describe, expect, it } from "vitest";
import { requireConnection } from "../src/app/services/connection";
import type { Hub } from "../src/hub/hub";

const hub = (connected: boolean, generation: number) => ({ connected, generation }) as unknown as Hub;

describe("requireConnection", () => {
  it("lets a form save on the connection it saves on, whichever it opened on", () => {
    // A form takes the generation per submit; a reconnect since it opened does not matter.
    expect(requireConnection(hub(true, 3))).toBe(3);
  });

  it("reports an operation that started on an earlier connection as changed, even offline", () => {
    expect(() => requireConnection(hub(true, 3), 2)).toThrow("Connection changed");
    expect(() => requireConnection(hub(false, 3), 2)).toThrow("Connection changed");
  });

  it("says the daemon is not connected rather than asking for a retry that cannot work", () => {
    expect(() => requireConnection(hub(false, 3))).toThrow("Not connected to the daemon.");
  });
});
