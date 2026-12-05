import { describe, expect, it } from "vitest";
import type { BoardChange } from "../src/app/services/boards";
import { attachPictures } from "../src/views/board/CardMetadata";

const file = (name: string, type: string, size = 3) => new File([new Uint8Array(size)], name, { type });

describe("attaching pictures", () => {
  it("saves supported pictures one at a time and reports the last skipped file", async () => {
    const saved: BoardChange[] = [];
    let saving = false;
    const save = async (body: BoardChange) => {
      // The board service refuses a second change while one is saving.
      expect(saving).toBe(false);
      saving = true;
      await Promise.resolve();
      saved.push(body);
      saving = false;
    };
    const skipped = await attachPictures([
      file("a.png", "image/png"),
      file("vector.svg", "image/svg+xml"),
      file("b.webp", "image/webp", 5),
      file("huge.png", "image/png", 10 * 1024 * 1024 + 1),
    ], save);
    expect(saved.map((body) => [body.action, body.kind, body.text, body.data?.length])).toEqual([
      ["attach", "image/png", "a.png", 3],
      ["attach", "image/webp", "b.webp", 5],
    ]);
    expect(skipped).toBe("huge.png is larger than 10 MiB.");
  });
});
