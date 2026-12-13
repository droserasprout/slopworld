import type { Hub } from "../../hub/hub";
import { CONNECTION_CHANGED, NOT_CONNECTED } from "../../hub/latestRequest";

/**
 * A disconnect can leave the result of a daemon mutation unknown. Take the generation when
 * an operation starts, not when its form opens: a form outlives reconnects.
 */
export function requireConnection(hub: Hub, generation = hub.generation): number {
  // An operation that started on an earlier connection has an unknown outcome, even offline.
  if (generation !== hub.generation) throw new Error(CONNECTION_CHANGED);
  if (!hub.connected) throw new Error(NOT_CONNECTED);
  return generation;
}
