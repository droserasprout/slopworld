//! Launch choices shared by session and worker editors.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";

export function createLaunchCatalog(hub: Hub) {
  return {
    templates: new Resource(hub, {
      load: async (hub) => (await hub.call("templates", "GET")).templates,
    }),
    presets: new Resource(hub, {
      load: (hub) => hub.call("presets", "GET"),
    }),
  };
}
