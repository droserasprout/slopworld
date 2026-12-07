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
  const profiles = new Resource(hub, {
    load: (hub) => hub.call("profiles", "GET"),
  });
  /** Run a profile change, then reload the list whatever happened. */
  const changeProfiles = async (run: () => Promise<unknown>) => {
    const generation = requireConnection(hub);
    try {
      await run();
    } finally {
      if (generation === hub.generation) void profiles.refresh();
    }
    requireConnection(hub, generation);
  };
  return {
    profiles,
    /** A new app profile, empty or with this computer's configuration copied in. */
    createProfile: (app: string, name: string, fromHost: boolean) =>
      changeProfiles(() => hub.call("profiles", "POST", { body: { app, name, fromHost } })),
    /** Copy this computer's configuration into a profile again; its login stays. */
    importProfile: (app: string, name: string) =>
      changeProfiles(() => hub.call("profileImport", "POST", { params: { app, name } })),
    removeProfile: (app: string, name: string) =>
      changeProfiles(() => hub.call("profile", "DELETE", { params: { app, name } })),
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
