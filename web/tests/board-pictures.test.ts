import { afterEach, describe, expect, it, vi } from "vitest";
import { type BoardChange, BoardsService } from "../src/app/services/boards";
import type { Hub } from "../src/hub/hub";
import { attachPictures, pictureFiles } from "../src/views/board/CardMetadata";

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
    const skipped = await attachPictures(
      [
        file("a.png", "image/png"),
        file("vector.svg", "image/svg+xml"),
        file("b.webp", "image/webp", 5),
        file("huge.png", "image/png", 10 * 1024 * 1024 + 1),
      ],
      save,
    );
    expect(saved.map((body) => [body.action, body.kind, body.text, body.data?.length])).toEqual([
      ["attach", "image/png", "a.png", 3],
      ["attach", "image/webp", "b.webp", 5],
    ]);
    expect(skipped).toBe("huge.png is larger than 10 MiB.");
  });
});

describe("pasted and dropped data", () => {
  it("keeps only image files", () => {
    const data = {
      files: [file("a.png", "image/png"), file("notes.txt", "text/plain"), file("b.svg", "image/svg+xml")],
    };
    expect(pictureFiles(data as unknown as DataTransfer).map((each) => each.name)).toEqual(["a.png", "b.svg"]);
    expect(pictureFiles(null)).toEqual([]);
  });
});

describe("picture cache", () => {
  afterEach(() => vi.restoreAllMocks());

  function service(fail: Set<string> = new Set()) {
    const fetched: string[] = [];
    const call = vi.fn(async (_route: string, _method: string, { params }: { params: { id: string } }) => {
      fetched.push(params.id);
      if (fail.has(params.id)) throw new Error("gone");
      return { mime: "image/png", data: new Uint8Array([1]) };
    });
    let next = 0;
    vi.spyOn(URL, "createObjectURL").mockImplementation(() => `blob:${next++}`);
    const revoked = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    return { boards: new BoardsService({ call } as unknown as Hub), fetched, revoked };
  }

  it("fetches each picture once and reuses its URL", async () => {
    const { boards, fetched } = service();
    const [first, again] = await Promise.all([boards.picture("a"), boards.picture("a")]);
    expect(first).toBe(again);
    expect(await boards.picture("a")).toBe(first);
    expect(fetched).toEqual(["a"]);
  });

  it("revokes the least recently used URL past 64 pictures", async () => {
    const { boards, fetched, revoked } = service();
    const first = await boards.picture("p0");
    for (let i = 1; i < 64; i++) await boards.picture(`p${i}`);
    // Using p0 again makes p1 the oldest.
    await boards.picture("p0");
    await boards.picture("p64");
    await Promise.resolve();
    expect(revoked.mock.calls).toEqual([["blob:1"]]);
    expect(await boards.picture("p0")).toBe(first);
    await boards.picture("p1");
    expect(fetched.filter((id) => id === "p1")).toHaveLength(2);
  });

  it("forgets a failed fetch so the next view retries", async () => {
    const fail = new Set(["a"]);
    const { boards, fetched } = service(fail);
    await expect(boards.picture("a")).rejects.toThrow("gone");
    fail.clear();
    await expect(boards.picture("a")).resolves.toMatch(/^blob:/);
    expect(fetched).toEqual(["a", "a"]);
  });
});
