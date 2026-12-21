//! The Try dialog's model: the dry run a Try sends (`flow_dry_run`) and which reply still shows.
//! Framework-free, so the rules are tested without a page; `StartDialog.tsx` renders it.
//!
//! Rules:
//! - Inputs map exactly as for Start (`startInputs`), event or not: the engine resolves the
//!   inputs before it loads a recorded event, so the event supplies none of them.
//! - A transcript shows only under the inputs and event it answered: an edit or another Try
//!   hides it, and a reply for an earlier draft, an overtaken Try or another connection never
//!   shows.

import type { StartInputs } from "../../app/services/runs";
import { Value } from "../../hub/value";
import type { FlowDryRunReply, FlowInput } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { type Draft, startInputs } from "./startInputs";

/** A recorded event as `OUTBOX:SEQ` (`board:42`), or null when the text is not one. */
export function parseEvent(text: string): { outbox: string; seq: bigint } | null {
  const match = /^\s*(board|workspace):(\d+)\s*$/.exec(text);
  return match ? { outbox: match[1]!, seq: BigInt(match[2]!) } : null;
}

/** What a dry run sends: the recorded event, if any, and the inputs. */
interface DryRunBody {
  readonly outbox?: string;
  readonly seq?: bigint;
  readonly inputs: StartInputs;
}

/** A Try's request, or the problems that stop it. */
export interface DryRunMapping {
  readonly body: DryRunBody | null;
  readonly eventProblem: string | null;
  readonly problems: Readonly<Record<string, string>>;
}

/** The dry run for `draft` and the event text (empty for none). */
export function dryRunRequest(declared: readonly FlowInput[], draft: Draft, eventText: string): DryRunMapping {
  const text = eventText.trim();
  const recorded = text ? parseEvent(text) : null;
  const eventProblem = text && !recorded ? "Name a recorded event as board:SEQ or workspace:SEQ." : null;
  const { inputs, problems } = startInputs(declared, draft);
  const blocked = eventProblem !== null || Object.keys(problems).length > 0;
  return { body: blocked ? null : { ...recorded, inputs }, eventProblem, problems };
}

/** The connection a Try ran on, as far as the dialog can tell. */
export interface TryConnection {
  readonly generation: number;
  readonly endpointIdentity: { get(): number | undefined };
}

interface Ticket {
  readonly draft: number;
  readonly attempt: number;
  readonly generation: number;
  readonly endpoint: number | undefined;
}

/** The Try dialog's transcript, error and busy state, and which replies still publish. */
export class DryRuns {
  readonly transcript = new Value<FlowDryRunReply | null>(null);
  readonly error = new Value<string | null>(null);
  readonly busy = new Value(false);

  /** Bumped by every edit of the inputs or the event. */
  #draft = 0;
  /** Bumped by every Try. */
  #attempt = 0;
  #disposed = false;

  constructor(private readonly hub: TryConnection) {}

  /** The inputs or the event changed: a transcript for the old ones no longer applies. */
  edited(): void {
    this.#draft++;
    this.transcript.set(null);
  }

  /** Try again: the previous transcript and error go, and only this reply may show. */
  run(send: () => Promise<FlowDryRunReply>): void {
    if (this.#disposed) return;
    const ticket: Ticket = {
      draft: this.#draft,
      attempt: ++this.#attempt,
      generation: this.hub.generation,
      endpoint: this.hub.endpointIdentity.get(),
    };
    this.transcript.set(null);
    this.error.set(null);
    this.busy.set(true);
    void send()
      .then(
        (reply) => {
          if (this.#current(ticket)) this.transcript.set(reply);
        },
        (failure: unknown) => {
          if (this.#current(ticket)) this.error.set(describeError(failure));
        },
      )
      .finally(() => {
        if (!this.#disposed && ticket.attempt === this.#attempt) this.busy.set(false);
      });
  }

  /** The dialog closed: nothing publishes any more. */
  dispose(): void {
    this.#disposed = true;
  }

  #current(ticket: Ticket): boolean {
    return (
      !this.#disposed &&
      ticket.attempt === this.#attempt &&
      ticket.draft === this.#draft &&
      ticket.generation === this.hub.generation &&
      ticket.endpoint === this.hub.endpointIdentity.get()
    );
  }
}
