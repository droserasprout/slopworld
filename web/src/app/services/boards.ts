import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import { documentVisibility, visiblePoll } from "../../platform/pageVisibility";
import type { BoardCatalog } from "../../protocol/gen/slopworld_pb";

import type { RequestOf } from "../../protocol/rpc";
import { applyDelta } from "./boardDelta";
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

const POLL_MS = 1500;

/** A polled read of one task's cards or one opened card, shared by its viewers. */
interface HeldRead {
  readonly resource: Resource<BoardCatalog>;
  readonly release: () => void;
  users: number;
}

/** A shown picture: its blob URL stays valid until `release`. */
export interface PictureHold {
  readonly url: Promise<string>;
  release(): void;
}

/** Catalogs that carry archived cards; any other catalog leaves them out. */
const withArchive = new WeakSet<BoardCatalog>();

/** Whether a catalog carries each column's `archivedCards`. */
export function carriesArchive(catalog: BoardCatalog | null | undefined): boolean {
  return !!catalog && withArchive.has(catalog);
}

/** What a board read selects. A held value's revision is sent back only for the same read. */
interface BoardRead {
  /** Only the cards linked to this task, in full. */
  readonly task?: string;
  /** Only this card, in full, with summaries of the cards it links to; archived too. */
  readonly card?: string;
  /** Archived cards too. */
  readonly archived?: boolean;
  /** Every card as a summary, brought up to date by deltas. */
  readonly summary?: boolean;
}

/**
 * Read the boards, keeping the held value when the daemon reports its revision current.
 * `since` applies only to a held catalog read with the same `archived` choice. A summary
 * read asks for a delta and merges it into the held catalog; a delta that places a card
 * the held catalog lacks is read again in full.
 */
async function conditionalRead(hub: Hub, resource: Resource<BoardCatalog>, read: BoardRead): Promise<BoardCatalog> {
  const archived = !!read.archived || !!read.card;
  const current = resource.value.get();
  const held = current && carriesArchive(current) === archived ? current : null;
  const query = (since: string | undefined) => ({
    task: read.task,
    card: read.card,
    since,
    archived: archived || undefined,
    summary: read.summary || undefined,
    delta: (read.summary && since !== undefined) || undefined,
  });
  let reply = await hub.call("boards", "GET", { query: query(held?.revision || undefined) });
  if (reply.unchanged && held) return held;
  if (reply.delta) {
    const merged = held ? applyDelta(held, reply) : undefined;
    reply = merged ?? (await hub.call("boards", "GET", { query: query(undefined) }));
  }
  if (archived) withArchive.add(reply);
  return reply;
}

export class BoardsService {
  readonly catalog: Resource<BoardCatalog>;
  readonly busy = new Value(false);

  #watchers = 0;
  /** Views showing archived cards; while any is open the catalog carries them. */
  #archiveViewers = 0;
  #stopPoll: (() => void) | undefined;
  /** Reads of one task's cards (`task:ID`) or one opened card (`card:ID`). */
  readonly #reads = new Map<string, HeldRead>();

  constructor(readonly hub: Hub) {
    // No push refreshes a board read. Project changes reach the boards through the
    // store's revision (each read reconciles boards with the projects), and every held
    // read polls with that revision, so a projects push (worktree and worker lifecycle,
    // config saves) would only add a read per push.
    this.catalog = new Resource<BoardCatalog>(hub, {
      load: () => conditionalRead(hub, this.catalog, { summary: true, archived: this.#archiveViewers > 0 }),
    });
    // Attachment IDs belong to one daemon: another endpoint's pictures are not cached.
    hub.endpointIdentity?.subscribe(() => this.#dropPictures());
  }

  watch(): () => void {
    const release = this.catalog.retain();
    this.#watchers++;
    this.#syncPoll();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      release();
      this.#watchers--;
      this.#syncPoll();
    };
  }

  /** Carry archived cards (`archivedCards` of each column) until the returned release. */
  watchArchive(): () => void {
    if (this.#archiveViewers++ === 0) void this.catalog.refresh();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      if (--this.#archiveViewers === 0) void this.catalog.refresh();
    };
  }

  /** One read of one card by ID or key, archived too; the reply has no boards when there is none. */
  readCard(reference: string): Promise<BoardCatalog> {
    return this.hub.call("boards", "GET", { query: { card: reference, archived: true, summary: true } });
  }

  /** The cards linked to a task, in full, polled while held. */
  watchTask(task: string): { readonly value: Value<BoardCatalog | null>; release(): void } {
    return this.#hold(`task:${task}`, { task });
  }

  /**
   * One card in full (comments and activity), with summaries of the cards it links to,
   * polled while held. The catalog's cards are summaries; an opened card reads this.
   */
  watchCard(card: string): { readonly value: Value<BoardCatalog | null>; release(): void } {
    return this.#hold(`card:${card}`, { card });
  }

  #hold(key: string, read: BoardRead): { readonly value: Value<BoardCatalog | null>; release(): void } {
    let entry = this.#reads.get(key);
    if (!entry) {
      const resource: Resource<BoardCatalog> = new Resource<BoardCatalog>(this.hub, {
        load: () => conditionalRead(this.hub, resource, read),
      });
      entry = { resource, release: resource.retain(), users: 0 };
      this.#reads.set(key, entry);
    }
    entry.users++;
    this.#syncPoll();
    const held = entry;
    let released = false;
    return {
      value: held.resource.value,
      release: () => {
        if (released) return;
        released = true;
        if (--held.users === 0) {
          held.release();
          this.#reads.delete(key);
        }
        this.#syncPoll();
      },
    };
  }

  #syncPoll(): void {
    const wanted = this.#watchers > 0 || this.#reads.size > 0;
    if (wanted && !this.#stopPoll) {
      this.#stopPoll = visiblePoll(this.hub.page ?? documentVisibility, POLL_MS, () => this.#pollOnce());
    } else if (!wanted && this.#stopPoll) {
      this.#stopPoll();
      this.#stopPoll = undefined;
    }
  }

  #pollOnce(): void {
    if (this.busy.get()) return;
    if (this.#watchers && !this.catalog.loading.get()) void this.catalog.refresh();
    for (const { resource } of this.#reads.values()) if (!resource.loading.get()) void resource.refresh();
  }

  readonly #pictures = new Map<string, CachedPicture>();

  /** Forget every cached picture; holders keep their URLs until they release them. */
  #dropPictures(): void {
    for (const entry of this.#pictures.values()) {
      if (!entry.users) void entry.url.then(URL.revokeObjectURL, () => {});
    }
    this.#pictures.clear();
  }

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
        // A picture the cache dropped while held (an endpoint switch) has no other owner.
        if (!held.users && this.#pictures.get(id) !== held) void held.url.then(URL.revokeObjectURL, () => {});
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
      await this.hub.call("boards", "POST", { body });
      requireConnection(this.hub, generation);
      // The reply carries only the edited card or board, so every view reads again: the
      // catalog as a delta of the cards the edit changed, held reads in full.
      await this.catalog.refresh();
      for (const { resource } of this.#reads.values()) void resource.refresh();
    } catch (error) {
      if (generation === this.hub.generation) void this.catalog.refresh();
      throw error;
    } finally {
      this.busy.set(false);
    }
  }
}
