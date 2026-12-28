import { create, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import type { HubClock } from "../src/hub/clock";
import { ClientMessageSchema, EventSchema } from "../src/protocol/gen/slopworld_pb";

export { SessionsReplySchema } from "../src/protocol/gen/slopworld_pb";
export const fromBinaryClient = (bytes: Uint8Array) => fromBinary(ClientMessageSchema, bytes);

export type EventInit = MessageInitShape<typeof EventSchema>;
/** A daemon event as the socket delivers it. */
export const event = (init: EventInit) => toBinary(EventSchema, create(EventSchema, init));

/** Let everything already due run: promises and zero-delay timers. */
export const tick = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

export function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

/** Timers run only when the test says so. */
export class ManualClock implements HubClock {
  #id = 0;
  readonly timers = new Map<number, { callback: () => void; ms: number }>();
  setTimeout(callback: () => void, ms: number): unknown {
    this.timers.set(++this.#id, { callback, ms });
    return this.#id;
  }
  clearTimeout(handle: unknown): void {
    this.timers.delete(handle as number);
  }
  get delays(): number[] {
    return [...this.timers.values()].map((timer) => timer.ms);
  }
  fire(): void {
    const timers = [...this.timers.values()];
    this.timers.clear();
    for (const timer of timers) timer.callback();
  }
}
