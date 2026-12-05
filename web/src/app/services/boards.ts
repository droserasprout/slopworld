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
/** Blob URLs kept for reuse; attachments never change, so only eviction revokes them. */
const PICTURE_CACHE = 64;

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

  readonly #pictures = new Map<string, Promise<string>>();

  /** A blob URL for an attachment's picture, fetched once and reused. */
  picture(id: string): Promise<string> {
    const cached = this.#pictures.get(id);
    if (cached) {
      this.#pictures.delete(id);
      this.#pictures.set(id, cached);
      return cached;
    }
    const url = this.hub
      .call("boardAttachment", "GET", { params: { id } })
      .then((reply) => URL.createObjectURL(new Blob([new Uint8Array(reply.data)], { type: reply.mime })));
    url.catch(() => this.#pictures.delete(id));
    this.#pictures.set(id, url);
    for (const [oldest, evicted] of this.#pictures) {
      if (this.#pictures.size <= PICTURE_CACHE) break;
      this.#pictures.delete(oldest);
      void evicted.then(URL.revokeObjectURL, () => {});
    }
    return url;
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
