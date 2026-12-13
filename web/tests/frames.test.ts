import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { ScreenViewSchema } from "../src/protocol/gen/slopworld_pb";
import { applyDelta, DeltaError, LiveDeltas } from "../src/terminal/frames";

const screen = (init: Parameters<typeof create<typeof ScreenViewSchema>>[1]) => create(ScreenViewSchema, init);

describe("row deltas", () => {
  it("shifts retained rows and replaces changed ones", () => {
    expect(applyDelta(["a", "b", "c"], 1, [2], ["d"])).toEqual(["b", "c", "d"]);
  });

  it("expands deltas against the last live frame", () => {
    const deltas = new LiveDeltas();
    expect(deltas.expand(screen({ name: "s", seq: 1n, lines: ["a", "b"] }))).toEqual(["a", "b"]);
    expect(deltas.expand(screen({ name: "s", seq: 2n, baseSeq: 1n, deltaRows: [1], lines: ["c"] }))).toEqual([
      "a",
      "c",
    ]);
  });

  it("rejects a delta whose base was skipped", () => {
    const deltas = new LiveDeltas();
    deltas.expand(screen({ name: "s", seq: 1n, lines: ["a"] }));
    expect(() => deltas.expand(screen({ name: "s", seq: 3n, baseSeq: 2n, deltaRows: [0], lines: ["x"] }))).toThrow(
      DeltaError,
    );
  });

  it("rejects a delta with no baseline on this socket", () => {
    expect(() => new LiveDeltas().expand(screen({ name: "s", seq: 2n, baseSeq: 1n }))).toThrow(DeltaError);
  });

  it("forgets the baselines that retain rejects and keeps the rest", () => {
    const deltas = new LiveDeltas();
    deltas.expand(screen({ name: "gone", seq: 1n, lines: ["a"] }));
    deltas.expand(screen({ name: "kept", seq: 1n, lines: ["b"] }));
    deltas.retain((name) => name === "kept");
    expect(() => deltas.expand(screen({ name: "gone", seq: 2n, baseSeq: 1n, deltaRows: [], lines: [] }))).toThrow(
      DeltaError,
    );
    expect(deltas.expand(screen({ name: "kept", seq: 2n, baseSeq: 1n, deltaRows: [], lines: [] }))).toEqual(["b"]);
  });

  it("does not let history replies become baselines", () => {
    const deltas = new LiveDeltas();
    deltas.expand(screen({ name: "s", seq: 1n, lines: ["live"] }));
    deltas.expand(screen({ name: "s", seq: 9n, off: 5, requestId: 1n, lines: ["old"] }));
    expect(deltas.expand(screen({ name: "s", seq: 2n, baseSeq: 1n, deltaRows: [], lines: [] }))).toEqual(["live"]);
  });
});
