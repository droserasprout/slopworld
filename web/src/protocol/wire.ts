//! Protobuf framing for daemon HTTP routes and socket messages.
//!
//! Generated types live in `gen/` (`npm run generate`). This module is the only
//! place that frames socket messages; HTTP routes go through `rpc.ts`.

import { create, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { DaemonHttpError } from "../transport/types";
import { ClientMessageSchema, ErrorSchema, type Event, EventSchema } from "./gen/slopworld_pb";

export type ClientPayload = MessageInitShape<typeof ClientMessageSchema>["payload"];

export function encodeClient(payload: ClientPayload): Uint8Array {
  return toBinary(ClientMessageSchema, create(ClientMessageSchema, { payload }));
}

export function decodeEvent(bytes: Uint8Array): Event {
  return fromBinary(EventSchema, bytes);
}

/** The daemon's explanation for a failed request, falling back to the status line. */
export function describeError(error: unknown): string {
  if (error instanceof DaemonHttpError) {
    try {
      const text = fromBinary(ErrorSchema, error.body).error;
      if (text) return text;
    } catch {
      // Not a Protobuf error body; use the status line.
    }
  }
  return error instanceof Error ? error.message : String(error);
}

/** A daemon error that ends in "See <docs URL>", such as a missing agent CLI, with the URL apart. */
export function splitGuide(text: string): { text: string; guide?: string } {
  const match = /\s*See (https:\/\/slopworld\.space\/docs\/\S+)$/.exec(text);
  return match ? { text: text.slice(0, match.index), guide: match[1] } : { text };
}
