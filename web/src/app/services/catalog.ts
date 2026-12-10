//! Launch choices shared by session and worker editors.

import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import type { PresetsReply } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { requireConnection } from "./connection";

type PresetKind = "sandbox_presets" | "app_presets";
type PresetDefinition = NonNullable<RequestOf<"preset", "PUT">["definition"]>;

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
  /** Run a preset change, then reload the list whatever happened. */
  const changePresets = async (run: () => Promise<unknown>) => {
    const generation = requireConnection(hub);
    try {
      await run();
    } finally {
      if (generation === hub.generation) void presets.refresh();
    }
    requireConnection(hub, generation);
  };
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
    /**
     * Replace a preset, building its definition from the daemon's current list: the PUT
     * replaces the whole definition, so edits made elsewhere must be read first.
     */
    async savePreset(kind: PresetKind, name: string, definition: (current: PresetsReply) => PresetDefinition) {
      const generation = requireConnection(hub);
      await presets.refresh();
      requireConnection(hub, generation);
      const failure = presets.error.get();
      const current = presets.value.get();
      if (failure || !current) throw new Error(failure ?? "The preset list did not load.");
      const body = { definition: definition(current) };
      await changePresets(() => hub.call("preset", "PUT", { params: { kind, name }, body }));
    },
    copyPreset: (kind: PresetKind, name: string, target: string) =>
      changePresets(() => hub.call("presetCopy", "POST", { params: { kind, name }, body: { name: target } })),
    removePreset: (kind: PresetKind, name: string) =>
      changePresets(() => hub.call("preset", "DELETE", { params: { kind, name } })),
  };
}

export type LaunchCatalog = ReturnType<typeof createLaunchCatalog>;
