//! Browser half of `slopworld.protobuf.v2.deflate` (`slopd/src/shared/socket_deflate.rs`,
//! which the desktop shell uses directly).
//!
//! Each daemon message is one sync-flushed segment of a per-socket raw-deflate stream
//! with the trailing `00 00 FF FF` stripped, as in RFC 7692. Segments reference earlier
//! ones, so the stream must be inflated in arrival order by one inflater per socket.
//! After a codec error the stream states have diverged: the caller closes the socket.

import { Inflate } from "fflate";

export const PROTOCOL = "slopworld.protobuf.v2";
export const DEFLATE_PROTOCOL = "slopworld.protobuf.v2.deflate";
/** The daemon's and the desktop shell's per-message limit. */
export const MAX_MESSAGE = 32 * 1024 * 1024;

const SYNC_TAIL = new Uint8Array([0, 0, 0xff, 0xff]);

export class MessageInflater {
  readonly #inflate = new Inflate();
  #chunks: Uint8Array[] = [];
  #size = 0;

  constructor(private readonly maxMessage = MAX_MESSAGE) {
    this.#inflate.ondata = (chunk) => {
      this.#size += chunk.length;
      if (this.#size > this.maxMessage) throw new Error(`compressed message exceeds ${this.maxMessage} bytes`);
      // fflate reuses its window buffer between pushes; keep a copy.
      this.#chunks.push(chunk.slice());
    };
  }

  /** One restored message. fflate inflates everything a sync flush completes, synchronously. */
  inflate(segment: Uint8Array): Uint8Array {
    this.#chunks = [];
    this.#size = 0;
    const input = new Uint8Array(segment.length + SYNC_TAIL.length);
    input.set(segment);
    input.set(SYNC_TAIL, segment.length);
    this.#inflate.push(input);
    if (this.#chunks.length === 1) return this.#chunks[0]!;
    const out = new Uint8Array(this.#size);
    let at = 0;
    for (const chunk of this.#chunks) {
      out.set(chunk, at);
      at += chunk.length;
    }
    return out;
  }
}
