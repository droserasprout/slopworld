import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { LibraryItem, LibraryReply } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

export class LibraryService {
  readonly items: Resource<LibraryItem[]>;
  readonly temporaryRoot: Resource<string>;
  readonly busy = new Value(false);

  constructor(readonly hub: Hub) {
    // A push and a read both carry the configuration's Library items (`Library::announce_library`,
    // `Library::library`), so a push applies directly.
    this.items = new Resource<LibraryItem[]>(hub, {
      refreshOn: ["library"],
      applyPush: (_, pushed) => (pushed as LibraryReply).library,
      load: async () => (await hub.call("library", "GET")).library,
      snapshot: true,
    });
    this.temporaryRoot = new Resource<string>(hub, {
      load: async () => (await hub.call("config", "GET")).metadata?.temporaryRoot ?? "",
    });
  }

  watch(): () => void {
    return this.items.retain();
  }

  save(item: RequestOf<"library", "POST">, previousName?: string): Promise<void> {
    const body = item;
    return this.#change(() =>
      previousName === undefined
        ? this.hub.call("library", "POST", { body })
        : this.hub.call("libraryItem", "PUT", { params: { name: previousName }, body }),
    );
  }

  remove(name: string): Promise<void> {
    return this.#change(() => this.hub.call("libraryItem", "DELETE", { params: { name } }));
  }

  async run(name: string, body: RequestOf<"libraryItemRun", "POST">): Promise<string> {
    const generation = requireConnection(this.hub);
    const reply = await this.hub.call("libraryItemRun", "POST", { params: { name }, body });
    if (generation !== this.hub.generation) throw new Error("Connection changed while starting the errand.");
    return reply.session;
  }

  pastePrompt(name: string, session: string): void {
    if (!this.hub.send({ case: "pastePrompt", value: { name: session, prompt: name } })) {
      throw new Error("Connect to the daemon before inserting a prompt.");
    }
  }

  async #change(write: () => Promise<unknown>): Promise<void> {
    if (this.busy.get()) throw new Error("A Library change is already being saved.");
    const generation = requireConnection(this.hub);
    this.busy.set(true);
    try {
      await write();
      if (generation !== this.hub.generation)
        throw new Error("Connection changed during the operation. Check the Library before retrying.");
    } finally {
      try {
        if (generation === this.hub.generation) await this.items.refresh();
      } finally {
        this.busy.set(false);
      }
    }
    requireConnection(this.hub, generation);
  }
}
