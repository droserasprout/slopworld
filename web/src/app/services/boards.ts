import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { BoardCatalog } from "../../protocol/gen/slopworld_pb";

import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

export type BoardChange = RequestOf<"boards", "POST">;

/** Picture types and size the daemon accepts (`ATTACHMENT_TYPES`, `ATTACHMENT_LIMIT`). */
export const PICTURE_TYPES: readonly string[] = ["image/png", "image/jpeg", "image/gif", "image/webp"];
export const PICTURE_LIMIT = 10 * 1024 * 1024;
/**
 * Blob URLs no thumbnail shows, kept for reuse. Attachments never change, so only
 * eviction revokes them, and never while one is shown.
 */
const PICTURE_CACHE = 64;

interface CachedPicture {
  readonly url: Promise<string>;
  users: number;
}

/** A shown picture: its blob URL stays valid until `release`. */
export interface PictureHold {
  readonly url: Promise<string>;
  release(): void;
}

export class BoardsService {
  readonly catalog: Resource<BoardCatalog>;
  readonly busy = new Value(false);

  constructor(readonly hub: Hub) {
    this.catalog = new Resource<BoardCatalog>(hub, {
      refreshOn: ["projects"],
      load: () => hub.call("boards", "GET"),
    });
  }

  watch(): () => void {
    const release = this.catalog.retain();
    const timer = setInterval(() => {
      if (!this.busy.get() && !this.catalog.loading.get()) void this.catalog.refresh();
    }, 1500);
    return () => {
      clearInterval(timer);
      release();
    };
  }

  readonly #pictures = new Map<string, CachedPicture>();

  /** A blob URL for an attachment's picture, fetched once and reused while held or cached. */
  picture(id: string): PictureHold {
    let entry = this.#pictures.get(id);
    if (entry) this.#pictures.delete(id);
    else {
      const url = this.hub
        .call("boardAttachment", "GET", { params: { id } })
        .then((reply) => URL.createObjectURL(new Blob([new Uint8Array(reply.data)], { type: reply.mime })));
      const created: CachedPicture = { url, users: 0 };
      url.catch(() => {
        if (this.#pictures.get(id) === created) this.#pictures.delete(id);
      });
      entry = created;
    }
    // Most recently used last.
    this.#pictures.set(id, entry);
    entry.users++;
    const held = entry;
    let released = false;
    return {
      url: held.url,
      release: () => {
        if (released) return;
        released = true;
        held.users--;
        this.#evictPictures();
      },
    };
  }

  /** Revoke the least recently used pictures nobody shows, past the cache size. */
  #evictPictures(): void {
    let idle = 0;
    for (const entry of this.#pictures.values()) if (!entry.users) idle++;
    for (const [id, entry] of this.#pictures) {
      if (idle <= PICTURE_CACHE) break;
      if (entry.users) continue;
      this.#pictures.delete(id);
      idle--;
      void entry.url.then(URL.revokeObjectURL, () => {});
    }
  }

  async edit(body: BoardChange): Promise<void> {
    if (this.busy.get()) throw new Error("A board change is already being saved.");
    const generation = requireConnection(this.hub);
    this.busy.set(true);
    try {
      const result = await this.hub.call("boards", "POST", { body });
      requireConnection(this.hub, generation);
      this.catalog.publish(result);
    } catch (error) {
      if (generation === this.hub.generation) void this.catalog.refresh();
      throw error;
    } finally {
      this.busy.set(false);
    }
  }
}
