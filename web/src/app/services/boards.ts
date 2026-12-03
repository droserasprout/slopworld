import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { BoardCatalog } from "../../protocol/gen/slopworld_pb";

import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

export type BoardChange = RequestOf<"boards", "POST">;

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
    }, 5000);
    return () => {
      clearInterval(timer);
      release();
    };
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
