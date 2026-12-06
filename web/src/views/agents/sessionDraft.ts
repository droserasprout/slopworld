//! Agent form parsing and portable template snapshots.

import type { SessionDraft } from "../../app/services/sessions";
import type { AgentTemplate, CommandPreset, SandboxPreset } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";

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

export function templateSettings(template?: AgentTemplate): SessionDraft {
  const defaults = template?.defaults;
  return {
    command: defaults?.command?.name,
    cmd: defaults?.cmd,
    args: defaults?.args,
    sandbox: defaults?.sandbox ?? [],
    sandboxSnapshots: defaults?.sandboxPresets,
    commandSnapshot: defaults?.command,
    network: defaults?.network,
    dns: defaults?.dns,
    limits: defaults?.limits,
    workers: defaults?.workers,
    permissions: defaults?.permissions,
    autostart: defaults?.autostart,
    autoResume: defaults?.autoResume,
    persistentTmp: defaults?.persistentTmp,
    initialPrompt: defaults?.initialPrompt,
  };
}

/**
 * The launch view of a catalog app: the daemon's flattened command line and no
 * features, as a captured snapshot pins it (`CommandPreset::flattened`).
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
  const sandbox = new Set<string>();
  const sandboxPresets: SandboxPreset[] = [];
  const pending = [...(draft.sandbox ?? []), ...(command?.sandbox ?? [])];
  for (const name of pending) {
    if (sandbox.has(name)) continue;
    const preset = available.find((definition) => definition.name === name);
    if (!preset) throw new Error(`Unknown sandbox preset: ${name}`);
    sandbox.add(name);
    sandboxPresets.push(preset);
    pending.push(...preset.requires);
  }
  return {
    name: draft.name?.trim(),
    version,
    description,
    defaults: {
      command: command ? launchCommand(command) : undefined,
      cmd: draft.cmd?.trim() ? draft.cmd : undefined,
      args: draft.args?.trim() ? draft.args : undefined,
      sandbox: [...sandbox],
      sandboxPresets,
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
