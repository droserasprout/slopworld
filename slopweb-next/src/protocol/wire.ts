//! Protobuf framing for daemon HTTP routes and socket messages.
//!
//! Generated types live in `gen/` (`npm run generate`). This module is the only
//! place that pairs routes with message schemas until a protocol.yaml generator exists.

import { create, fromBinary, toBinary, type MessageInitShape } from "@bufbuild/protobuf";
import {
  ClientMessageSchema,
  ErrorSchema,
  EventSchema,
  HealthSchema,
  SessionsReplySchema,
  type Event,
  type Health,
  type SessionsReply,
} from "./gen/slopworld_pb";
import { DaemonHttpError, type Transport } from "../transport/types";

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

export const api = {
  async health(transport: Transport): Promise<Health> {
    return fromBinary(HealthSchema, await transport.http("GET", "/api/health"));
  },
  async sessions(transport: Transport): Promise<SessionsReply> {
    return fromBinary(SessionsReplySchema, await transport.http("GET", "/api/sessions"));
  },
};
