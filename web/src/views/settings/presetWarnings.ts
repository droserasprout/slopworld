//! Resolve sandbox warnings through the dependency catalog, matching PresetWarnings.

export interface WarningPreset {
  name?: string;
  requires: readonly string[];
  warningLevel?: string;
  tmux?: boolean;
  daemonConfig?: boolean;
  escapes?: string;
}

export function presetWarning(root: WarningPreset, presets: readonly WarningPreset[]) {
  const byName = new Map(presets.map((preset) => [preset.name, preset]));
  const queue = [root];
  const seen = new Set<string | undefined>();
  let tone: "warn" | "host-control" | undefined;
  const details: string[] = [];
  for (const current of queue) {
    if (seen.has(current.name)) continue;
    seen.add(current.name);
    const declared = current.warningLevel;
    const host =
      current.tmux || current.daemonConfig || (!!declared && declared !== "none" && declared !== "sensitive");
    if (host || declared === "sensitive") {
      if (host) tone = "host-control";
      else tone ??= "warn";
      const reasons = [
        current.escapes?.trim().replace(/\.+$/, ""),
        current.tmux && "Can control host terminals through the daemon's tmux socket",
        current.daemonConfig && "Can read and use the daemon root credential",
      ].filter(Boolean);
      const reason = reasons.length ? reasons.join(". ") : "Access declared by this preset";
      details.push(`${host ? "Host control" : "Sensitive access"} via ${current.name}: ${reason}.`);
    }
    for (const name of current.requires) {
      const dependency = byName.get(name);
      if (dependency) queue.push(dependency);
    }
  }
  return { tone, details: details.join("\n") };
}
