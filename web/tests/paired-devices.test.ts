import { describe, expect, it } from "vitest";
import { deviceName } from "../src/views/settings/pages/pairedDevices";

describe("paired device names", () => {
  it("names the browser and system of a User-Agent label", () => {
    const names = [
      "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0",
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15",
      "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36 Edg/140.0.0.0",
      "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36",
      "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
    ].map(deviceName);
    expect(names).toEqual([
      "Firefox on Linux",
      "Safari on macOS",
      "Edge on Windows",
      "Chrome on Android",
      "Safari on iPhone",
    ]);
  });

  it("keeps a label it cannot read, and names an empty one", () => {
    expect(deviceName("curl/8.9")).toBe("curl/8.9");
    expect(deviceName("")).toBe("Browser");
  });
});
