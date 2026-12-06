//! Launch choices shared by session and worker editors.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

export function createLaunchCatalog(hub: Hub) {
  const templates = new Resource(hub, {
    load: async (hub) => (await hub.call("templates", "GET")).templates,
  });
  templates.retain();
  const presets = new Resource(hub, {
    load: (hub) => hub.call("presets", "GET"),
  });
  return {
    templates,
    async saveTemplate(body: RequestOf<"template", "PUT">, previous?: string) {
      const generation = requireConnection(hub);
      if (previous) await hub.call("template", "PUT", { params: { name: previous }, body });
      else
        await hub.call("templates", "POST", {
          body: { name: body.name, description: body.description, version: body.version, defaults: body.defaults },
        });
      requireConnection(hub, generation);
      void templates.refresh();
    },
    /** Delete at the listed version, so a newer edit elsewhere is not lost. */
    async removeTemplate(template: { name: string; version: bigint }) {
      const generation = requireConnection(hub);
      try {
        await hub.call("template", "DELETE", {
          params: { name: template.name },
          query: { version: String(template.version) },
        });
      } finally {
        if (generation === hub.generation) void templates.refresh();
      }
      requireConnection(hub, generation);
    },
    async captureTemplate(source: string, name: string) {
      const generation = requireConnection(hub);
      await hub.call("templates", "POST", { body: { source, name } });
      requireConnection(hub, generation);
      void templates.refresh();
    },
    presets,
    /** Remove a user preset or override, then publish the catalog without it. */
    async removePreset(kind: "sandbox_presets" | "app_presets", name: string) {
      const generation = requireConnection(hub);
      try {
        await hub.call("preset", "DELETE", { params: { kind, name } });
      } finally {
        if (generation === hub.generation) void presets.refresh();
      }
      requireConnection(hub, generation);
    },
  };
}
