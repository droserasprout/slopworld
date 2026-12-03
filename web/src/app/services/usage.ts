//! Provider windows keep their own last-good poll timestamps.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import type { UsageRow, UsageSnapshot } from "../../protocol/gen/slopworld_pb";

export function createUsage(hub: Hub) {
  return new Resource(hub, {
    load: (hub) => hub.call("usage", "GET"),
    refreshOn: ["usage"],
    applyPush: (_, usage) => usage,
    snapshot: true,
  });
}

export function resetDeadline(snapshot: UsageSnapshot, row: UsageRow): number | undefined {
  const fetched = snapshot.sourceFetchedMs[row.provider] ?? snapshot.fetchedMs;
  const reset = row.window?.resetsIn;
  if (fetched <= 0n || reset === undefined) return undefined;
  return Number(fetched + reset * 1000n);
}
