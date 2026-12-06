import { afterEach, describe, expect, it, vi } from "vitest";
import { type BoardChange, BoardsService } from "../src/app/services/boards";
import type { Hub } from "../src/hub/hub";
import { Value } from "../src/hub/value";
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

  /** Show a picture and stop showing it at once: it stays cached, idle. */
  const view = async (boards: BoardsService, id: string) => {
    const hold = boards.picture(id);
    try {
      return await hold.url;
    } finally {
      hold.release();
    }
  };

  it("fetches a picture again after the endpoint changes", async () => {
    const fetched: string[] = [];
    const call = vi.fn(async (_route: string, _method: string, { params }: { params: { id: string } }) => {
      fetched.push(params.id);
      return { mime: "image/png", data: new Uint8Array([1]) };
    });
    vi.spyOn(URL, "createObjectURL").mockImplementation(() => "blob:x");
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    const endpointIdentity = new Value<number | undefined>(1);
    const boards = new BoardsService({ call, endpointIdentity } as unknown as Hub);
    await view(boards, "a");
    endpointIdentity.set(2);
    await view(boards, "a");
    expect(fetched).toEqual(["a", "a"]);
  });

  it("revokes a picture held across an endpoint change once its holder releases it", async () => {
    const call = vi.fn(async () => ({ mime: "image/png", data: new Uint8Array([1]) }));
    vi.spyOn(URL, "createObjectURL").mockImplementation(() => "blob:held");
    const revoked = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    const endpointIdentity = new Value<number | undefined>(1);
    const boards = new BoardsService({ call, endpointIdentity } as unknown as Hub);
    const hold = boards.picture("a");
    await hold.url;
    endpointIdentity.set(2);
    expect(revoked).not.toHaveBeenCalled();
    hold.release();
    await Promise.resolve();
    expect(revoked.mock.calls).toEqual([["blob:held"]]);
  });

  it("fetches each picture once and reuses its URL", async () => {
    const { boards, fetched } = service();
    const [first, again] = await Promise.all([view(boards, "a"), view(boards, "a")]);
    expect(first).toBe(again);
    expect(await view(boards, "a")).toBe(first);
    expect(fetched).toEqual(["a"]);
  });

  it("revokes the least recently used idle URL past 64 pictures", async () => {
    const { boards, fetched, revoked } = service();
    const first = await view(boards, "p0");
    for (let i = 1; i < 64; i++) await view(boards, `p${i}`);
    // Using p0 again makes p1 the oldest.
    await view(boards, "p0");
    await view(boards, "p64");
    await Promise.resolve();
    expect(revoked.mock.calls).toEqual([["blob:1"]]);
    expect(await view(boards, "p0")).toBe(first);
    await view(boards, "p1");
    expect(fetched.filter((id) => id === "p1")).toHaveLength(2);
  });

  it("never revokes a picture still shown, and evicts it once released", async () => {
    const { boards, revoked } = service();
    const shown = boards.picture("shown");
    const url = await shown.url;
    for (let i = 0; i < 70; i++) await view(boards, `p${i}`);
    await Promise.resolve();
    expect(revoked.mock.calls.flat()).not.toContain(url);
    // Released, it is the oldest idle picture past the limit.
    shown.release();
    shown.release();
    await Promise.resolve();
    expect(revoked.mock.calls.flat()).toContain(url);
  });

  it("forgets a failed fetch so the next view retries", async () => {
    const fail = new Set(["a"]);
    const { boards, fetched } = service(fail);
    await expect(view(boards, "a")).rejects.toThrow("gone");
    fail.clear();
    await expect(view(boards, "a")).resolves.toMatch(/^blob:/);
    expect(fetched).toEqual(["a", "a"]);
  });
});
