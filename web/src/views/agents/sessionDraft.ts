//! Agent form parsing and portable template snapshots.

import type { SessionDraft } from "../../app/services/sessions";
import type {
  AgentTemplate,
  AgentTemplateDefaults,
  CommandPreset,
  SandboxPreset,
  SessionLaunchView,
  SessionView,
} from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import type { Choice } from "../../ui/kit/ChoiceList";
import { presetWarning } from "../settings/presetWarnings";

export const limitFields = {
  memoryMb: "Memory (MiB)",
  pids: "Max processes and threads",
  nofile: "Open files per process",
  cpuPct: "CPU (% of one core)",
} as const;

export type LimitField = keyof typeof limitFields;
export const limitKeys = Object.keys(limitFields) as LimitField[];
export type LimitText = Record<LimitField, string>;

export function limitText(limits: SessionDraft["limits"]): LimitText {
  return {
    memoryMb: String(limits?.memoryMb ?? ""),
    pids: String(limits?.pids ?? ""),
    nofile: String(limits?.nofile ?? ""),
    cpuPct: String(limits?.cpuPct ?? ""),
  };
}

export function parseLimits(text: LimitText): SessionDraft["limits"] {
  const limits: Partial<Record<LimitField, number>> = {};
  for (const key of limitKeys) {
    const value = text[key].trim();
    if (!value) continue;
    const number = Number(value);
    if (!/^\+?\d+$/.test(value) || number < 1 || number > 0xffffffff) {
      throw new Error("Resource limits must be positive whole numbers, or blank for no configured cap.");
    }
    limits[key] = number;
  }
  return Object.keys(limits).length ? limits : undefined;
}

export function parseDns(text: string): string[] {
  const parts = text.split(/[,;\s]+/).filter(Boolean);
  if (!parts.length) throw new Error("DNS: enter at least one IPv4 DNS server.");
  if (parts.length > 2) throw new Error("DNS: enter at most two IPv4 DNS servers.");
  const servers = parts.map((part) => {
    const octets = part.split(".").map(Number);
    if (!/^\d{1,3}(\.\d{1,3}){3}$/.test(part) || octets.some((byte) => byte > 255)) {
      throw new Error(`DNS: ${part} is not an IPv4 address.`);
    }
    if (octets.every((byte) => byte === 0) || (octets[0]! >= 224 && octets[0]! <= 239)) {
      throw new Error(`DNS: ${part} must be a unicast IPv4 address.`);
    }
    return octets.join(".");
  });
  if (new Set(servers).size !== servers.length) throw new Error("DNS: servers must be unique.");
  return servers;
}

/** The launch settings a template's defaults and a session's launch view share. */
function launchSettings(launch: AgentTemplateDefaults | SessionLaunchView | undefined): SessionDraft {
  return {
    command: launch?.command,
    cmd: launch?.cmd,
    args: launch?.args,
    sandbox: launch?.sandbox ?? [],
    network: launch?.network,
    dns: launch?.dns,
    limits: launch?.limits,
    workers: launch?.workers,
    permissions: launch?.permissions,
    autostart: launch?.autostart,
    autoResume: launch?.autoResume,
    persistentTmp: launch?.persistentTmp,
    initialPrompt: launch?.initialPrompt,
  };
}

export function templateSettings(template?: AgentTemplate): SessionDraft {
  const defaults = template?.defaults;
  // A session's launch view states its profile as a resolved app profile, so only templates carry these as set.
  return { ...launchSettings(defaults), allow: defaults?.allow, profile: defaults?.profile };
}

/** An errand has a launch view but no saved configuration: duplicating it starts from the view. */
export function errandDraft(source: SessionView): SessionDraft {
  return { project: source.project, worktree: source.worktree, ...launchSettings(source.launch) };
}

/**
 * The launch view of a catalog app: the daemon's flattened command line and no
 * features (`CommandPreset::flattened`).
 */
export function launchCommand(command: CommandPreset): CommandPreset {
  return {
    ...command,
    cmd: command.launchCmd ?? command.cmd,
    features: [],
    settingsFlag: undefined,
    launchCmd: undefined,
  };
}

export function sandboxDependencies(roots: readonly string[], catalog: readonly SandboxPreset[]): Set<string> {
  const byName = new Map(catalog.map((preset) => [preset.name, preset]));
  const pending = [...roots];
  const required = new Set<string>();
  for (const name of pending) {
    for (const dependency of byName.get(name)?.requires ?? []) {
      if (required.has(dependency)) continue;
      required.add(dependency);
      pending.push(dependency);
    }
  }
  return required;
}

export function templateRequest(
  draft: SessionDraft,
  description: string,
  version: bigint,
  command: CommandPreset | undefined,
  available: readonly SandboxPreset[],
): RequestOf<"template", "PUT"> {
  if (draft.command && !command) throw new Error(`Unknown command: ${draft.command}`);
  // Names only: an agent created from the template resolves them when it starts.
  const sandbox = [...new Set(draft.sandbox ?? [])];
  const missing = sandbox.find((name) => !available.some((definition) => definition.name === name));
  if (missing) throw new Error(`Unknown sandbox preset: ${missing}`);
  return {
    name: draft.name?.trim(),
    version,
    description,
    defaults: {
      command: command?.name,
      cmd: draft.cmd?.trim() ? draft.cmd : undefined,
      args: draft.args?.trim() ? draft.args : undefined,
      sandbox,
      allow: draft.allow ?? {},
      profile: draft.profile?.trim() ? draft.profile : undefined,
      network: draft.network,
      dns: draft.dns,
      limits: draft.limits,
      workers: draft.workers,
      permissions: draft.permissions,
      autostart: draft.autostart,
      autoResume: draft.autoResume,
      persistentTmp: draft.persistentTmp,
      initialPrompt: draft.initialPrompt,
    },
  };
}

/**
 * The agent form's preset checklist: presets from the command and those they require
 * (fixed), this agent's or template's own additions, then the custom presets on offer.
 * Built-in presets are reached through the Access switches and app presets instead.
 */
export function sandboxChoices(input: {
  /** The presets this agent or template adds. */
  selected: readonly string[];
  /** The presets its command brings. */
  inherited: readonly string[];
  catalog: readonly SandboxPreset[];
  /** Presets an Access switch controls; choosing one here has no effect. */
  switchOwned: ReadonlySet<string>;
  template: boolean;
}): { choices: Choice[]; warnings: string[] } {
  const { selected, inherited, catalog } = input;
  const required = sandboxDependencies([...inherited, ...selected], catalog);
  const definitions = new Map(catalog.map((preset) => [preset.name, preset]));
  const system = (name: string) => definitions.get(name)?.source === "system";
  const names = [...new Set([...inherited, ...selected, ...required, ...definitions.keys()])]
    .filter((name): name is string => !!name && name !== "global")
    .sort((a, b) => Number(system(b)) - Number(system(a)) || a.localeCompare(b, undefined, { sensitivity: "base" }));
  const groups = {
    command: [] as Choice[],
    required: [] as Choice[],
    added: [] as Choice[],
    available: [] as Choice[],
  };
  for (const name of names) {
    const definition = definitions.get(name);
    const warning = definition && presetWarning(definition, catalog);
    const label = input.switchOwned.has(name)
      ? `${name} (ignored: use the Access switches)`
      : definition
        ? name
        : `${name} (missing)`;
    const base = {
      key: name,
      label,
      tip: [warning?.details, definition?.description].filter(Boolean).join("\n"),
      warn: !definition || !!warning?.tone,
    };
    if (inherited.includes(name)) groups.command.push({ ...base, group: "From command", locked: true, on: true });
    else if (required.has(name) && !selected.includes(name))
      groups.required.push({ ...base, group: "Required by selected presets", locked: true, on: true });
    if (selected.includes(name))
      groups.added.push({ ...base, group: input.template ? "Added by template" : "Added by this agent", on: true });
    else if (!inherited.includes(name) && !required.has(name) && definition?.source === "user")
      groups.available.push({ ...base, group: "Available additions", on: false });
  }
  const warnings = [...inherited, ...selected, "global"].flatMap((name) => {
    const definition = definitions.get(name);
    return definition ? presetWarning(definition, catalog).details.split("\n").filter(Boolean) : [];
  });
  return {
    choices: [...groups.command, ...groups.required, ...groups.added, ...groups.available],
    warnings: [...new Set(warnings)],
  };
}
