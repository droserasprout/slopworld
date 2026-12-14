import { describe, expect, it } from "vitest";
import { splitGuide } from "../src/protocol/wire";

describe("splitGuide", () => {
  it("lifts a trailing docs link out of a daemon error", () => {
    const url = "https://slopworld.space/docs/resources/troubleshooting.html#the-agent-command-is-not-found";
    expect(splitGuide(`The agent command claude was not found on the daemon's PATH: /usr/bin. See ${url}`)).toEqual({
      text: "The agent command claude was not found on the daemon's PATH: /usr/bin.",
      guide: url,
    });
  });

  it("leaves other errors and foreign links alone", () => {
    expect(splitGuide("Session a is already running.")).toEqual({ text: "Session a is already running." });
    expect(splitGuide("See https://example.com/x")).toEqual({ text: "See https://example.com/x" });
  });
});
