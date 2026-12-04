//! The daemon's usage snapshot. Provider windows keep their own last-good poll
//! timestamps; `usageFormat` turns them into the readout's figures.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";

export function createUsage(hub: Hub) {
  return new Resource(hub, {
    load: (hub) => hub.call("usage", "GET"),
    refreshOn: ["usage"],
    applyPush: (_, usage) => usage,
    snapshot: true,
  });
}
