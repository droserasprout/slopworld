import { describe, expect, it } from "vitest";
import { noticeTimeout } from "../src/ui/kit/notice";

const action = { label: "Open", run: () => {} };

describe("how long a notice stays", () => {
  it("keeps a confirmation short and gives an action time to be reached", () => {
    expect(noticeTimeout({ text: "Text copied", tone: "success" })).toBe(3000);
    expect(noticeTimeout({ text: "Agent finished", tone: "info", action })).toBe(12000);
  });

  it("gives a failure time to be read, by its length, within a limit", () => {
    const short = noticeTimeout({ text: "Nothing is playing", tone: "danger" });
    const long = noticeTimeout({ text: "x".repeat(150), tone: "danger" });
    expect(short).toBeGreaterThan(6000);
    expect(long).toBe(15000);
    expect(noticeTimeout({ text: "x".repeat(5000), tone: "danger" })).toBe(20000);
  });

  it("never shortens a failure because it has an action", () => {
    expect(noticeTimeout({ text: "Crashed", tone: "danger", action })).toBe(12000);
    expect(noticeTimeout({ text: "x".repeat(200), tone: "danger", action })).toBe(18000);
  });
});
