import type { Hub } from "../../hub/hub";

/** A disconnect can leave the result of a daemon mutation unknown. */
export function requireConnection(hub: Hub, generation = hub.generation): number {
  if (!hub.connected || generation !== hub.generation) {
    throw new Error("Connection changed. Check the latest daemon state before retrying.");
  }
  return generation;
}
