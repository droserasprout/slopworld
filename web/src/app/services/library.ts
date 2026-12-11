import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import { documentVisibility, visiblePoll } from "../../platform/pageVisibility";
import type { LibraryItem, LibraryReply } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

export class LibraryService {
  readonly items: Resource<LibraryItem[]>;
  readonly temporaryRoot: Resource<string>;
  readonly busy = new Value(false);
  #readers = 0;
  #stopPoll: (() => void) | undefined;

  constructor(readonly hub: Hub) {
    // A push carries the same list as a read (`Services::library`), so it applies directly.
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
    const release = this.items.retain();
    if (this.#readers++ === 0) {
      // Pushes carry timer changes; this only catches a missed one, so a hidden page skips it.
      this.#stopPoll = visiblePoll(this.hub.page ?? documentVisibility, 5000, () => {
        if (
          !this.busy.get() &&
          !this.items.loading.get() &&
          this.items.value.get()?.some((item) => item.kind === "timer")
        ) {
          void this.items.refresh();
        }
      });
    }
    let released = false;
    return () => {
      if (released) return;
      released = true;
      release();
      if (--this.#readers === 0) this.#stopPoll?.();
    };
  }

  save(item: RequestOf<"library", "POST">, previousName?: string): Promise<void> {
    const body = { ...item, timerStatus: undefined };
    return this.#change(() =>
      previousName === undefined
        ? this.hub.call("library", "POST", { body })
        : this.hub.call("libraryItem", "PUT", { params: { name: previousName }, body }),
    );
  }

  remove(name: string): Promise<void> {
    return this.#change(() => this.hub.call("libraryItem", "DELETE", { params: { name } }));
  }

  runTimer(name: string): Promise<void> {
    return this.#change(() => this.hub.call("timerRun", "POST", { params: { name } }));
  }

  async preview(timer: RequestOf<"timerPreview", "POST">): Promise<bigint[]> {
    const generation = requireConnection(this.hub);
    const reply = await this.hub.call("timerPreview", "POST", { body: timer });
    if (generation !== this.hub.generation) throw new Error("Connection changed while previewing the schedule.");
    return reply.nextAt;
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
