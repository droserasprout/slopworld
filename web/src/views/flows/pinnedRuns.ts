//! Which source version each live run on a flow page is pinned to, and so which runs the shown
//! diagram may mark. Framework-free; `FlowView.tsx` feeds it the live runs and renders the split.
//!
//! A run follows the version it started on (`RunDetail.source_hash`), and its current line is a
//! line of that version: on a diagram of another version the same line may hold an unrelated
//! call. `RunSummary` does not carry the hash, so each live run's detail is read once; the hash
//! never changes for a run, so it is kept until the run leaves the page or the client talks to
//! another daemon. A run whose hash is not known yet is not placed anywhere.

import { Value } from "../../hub/value";
import type { RunSummary } from "../../protocol/gen/slopworld_pb";

/** The daemon the hashes were read from. */
export interface PinnedConnection {
  readonly endpointIdentity: { get(): number | undefined };
}

/** The pinned source hash of each followed live run, read once per run. */
export class PinnedRuns {
  /** Run ID to the hash of the source version it is pinned to. */
  readonly hashes = new Value<ReadonlyMap<string, string>>(new Map());

  /** Runs whose read is under way or done, on `#endpoint`. */
  readonly #asked = new Set<string>();
  #followed: ReadonlySet<string> = new Set();
  #endpoint: number | undefined;
  #disposed = false;

  constructor(
    private readonly hub: PinnedConnection,
    private readonly read: (id: string) => Promise<string>,
  ) {
    this.#endpoint = hub.endpointIdentity.get();
  }

  /** Follow these runs: read the hash of each new one, forget those gone. */
  follow(ids: readonly string[]): void {
    if (this.#disposed) return;
    const endpoint = this.hub.endpointIdentity.get();
    // Another daemon's runs share no history with this one's: start over.
    if (endpoint !== this.#endpoint) {
      this.#endpoint = endpoint;
      this.#asked.clear();
      this.hashes.set(new Map());
    }
    this.#followed = new Set(ids);
    for (const id of this.#asked) if (!this.#followed.has(id)) this.#asked.delete(id);
    const held = this.hashes.get();
    if ([...held.keys()].some((id) => !this.#followed.has(id)))
      this.hashes.set(new Map([...held].filter(([id]) => this.#followed.has(id))));
    for (const id of ids) {
      if (this.#asked.has(id)) continue;
      this.#asked.add(id);
      void this.#ask(id, endpoint);
    }
  }

  dispose(): void {
    this.#disposed = true;
  }

  async #ask(id: string, endpoint: number | undefined): Promise<void> {
    const current = () => !this.#disposed && endpoint === this.#endpoint && this.#followed.has(id);
    try {
      const hash = await this.read(id);
      if (!current() || !hash) return;
      this.hashes.set(new Map([...this.hashes.get(), [id, hash]]));
    } catch {
      // Not placed for now; the next change of the live runs asks again.
      if (current()) this.#asked.delete(id);
    }
  }
}

/** Live runs split by the diagram they belong on. */
export interface RunPlacement {
  /** Pinned to the version the diagram draws: their markers go on it. */
  readonly placed: readonly RunSummary[];
  /** Pinned to another version: their lines are not this diagram's. */
  readonly older: readonly RunSummary[];
}

/**
 * Place live runs on a diagram of the version `diagramHash` (null for the unsaved draft's, which
 * no run follows). A run whose pinned hash is not known yet is in neither list.
 */
export function placeRuns(
  runs: readonly RunSummary[],
  hashes: ReadonlyMap<string, string>,
  diagramHash: string | null,
): RunPlacement {
  if (diagramHash === null) return { placed: [], older: [] };
  const placed: RunSummary[] = [];
  const older: RunSummary[] = [];
  for (const run of runs) {
    const hash = hashes.get(run.id);
    if (hash === undefined) continue;
    (hash === diagramHash ? placed : older).push(run);
  }
  return { placed, older };
}
