//! Which reply of several overlapping requests may publish. A request takes a ticket with the
//! draft revision it was computed for; a reply publishes only when no later ticket has
//! published already and, unless the caller allows it, the draft is still that revision. So a
//! slow check finishing after a faster, newer one never overwrites its result.

export interface Ticket {
  readonly seq: number;
  /** The draft revision the request was computed for. */
  readonly revision: number;
}

export class ReplyOrder {
  #issued = 0;
  #published = 0;

  begin(revision: number): Ticket {
    return { seq: ++this.#issued, revision };
  }

  /** Whether the reply for `ticket` may publish now, given the current draft revision. */
  accept(ticket: Ticket, revision: number, anyRevision = false): boolean {
    if (ticket.seq <= this.#published) return false;
    if (!anyRevision && ticket.revision !== revision) return false;
    this.#published = ticket.seq;
    return true;
  }

  /** Drop every reply still in flight, as when the draft is replaced wholesale. */
  reset(): void {
    this.#published = this.#issued;
  }
}
