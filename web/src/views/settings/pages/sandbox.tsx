//! Sandbox preset fields. PresetEditor owns persistence, selection and drafts.

import type { Value } from "../../../hub/value";
import type { PresetsReply, SandboxPreset } from "../../../protocol/gen/slopworld_pb";
import type { ConfigField } from "../ConfigPage";
import { options } from "../controls";
import type { Fields } from "../draft";
import { lines, PresetEditor } from "../PresetEditor";

const lists = [
  ["requires", "Required presets"],
  ["ro", "Read-only paths"],
  ["rw", "Writable paths"],
  ["dev", "Device binds"],
  ["private", "Private paths"],
  ["seed", "Seed paths"],
  ["shared", "Shared paths"],
  ["skip", "Excluded paths"],
  ["cache", "Cache paths"],
  ["env", "Inherited environment variables"],
] as const;

/** One `NAME=value` per line, each name once: a repeated name would keep only its last value. */
export function setenvError(text: string): string | undefined {
  const rows = lines(text);
  if (rows.some((row) => !/^[a-zA-Z_][a-zA-Z0-9_]*=/.test(row))) return "Use NAME=value on each line.";
  const names = rows.map((row) => row.slice(0, row.indexOf("=")));
  const repeated = names.find((name, index) => names.indexOf(name) !== index);
  return repeated ? `${repeated} is set more than once.` : undefined;
}

const fields: readonly ConfigField[] = [
  { path: "description", label: "Description" },
  ...lists.map(([path, label]) => ({ path, label, kind: "text" as const })),
  {
    path: "setenv",
    label: "Environment overrides (NAME=value)",
    kind: "text",
    validate: setenvError,
  },
  {
    path: "warningLevel",
    label: "Warning level",
    options: options(
      ["none", "No declared warning"],
      ["sensitive", "Sensitive access"],
      ["host_control", "Host control"],
    ),
  },
  { path: "escapes", label: "Warning text", kind: "text" },
  { path: "tmux", label: "Expose tmux", kind: "boolean" },
  { path: "daemonConfig", label: "Expose daemon configuration", kind: "boolean" },
];

function fieldsOf(entry?: SandboxPreset) {
  return {
    ...Object.fromEntries(lists.map(([key]) => [key, entry?.[key].join("\n") ?? ""])),
    description: entry?.description ?? "",
    warningLevel: entry?.warningLevel ?? "none",
    escapes: entry?.escapes ?? "",
    setenv: Object.entries(entry?.setenv ?? {})
      .map(([key, value]) => `${key}=${value}`)
      .join("\n"),
    tmux: String(entry?.tmux ?? false),
    daemonConfig: String(entry?.daemonConfig ?? false),
  };
}

/** How a sandbox preset maps to the form and back; `PresetEditor` owns the rest. */
export const sandboxPresetForm = {
  entries: (catalog: PresetsReply) => catalog.presets,
  fieldsOf,
  definition: (_: SandboxPreset | undefined, fields: Fields) => ({
    case: "sandbox" as const,
    value: {
      ...Object.fromEntries(lists.map(([key]) => [key, lines(fields[key] ?? "")])),
      description: fields.description,
      warningLevel: fields.warningLevel || undefined,
      escapes: fields.escapes,
      setenv: Object.fromEntries(
        (fields.setenv ?? "")
          .split("\n")
          .filter((row) => row.trim())
          .map((row) => {
            const equal = row.indexOf("=");
            return [row.slice(0, equal).trim(), row.slice(equal + 1)];
          }),
      ),
      tmux: fields.tmux === "true",
      daemonConfig: fields.daemonConfig === "true",
    },
  }),
};

export function SandboxSettings(newPreset: Value<boolean>) {
  return <PresetEditor newPreset={newPreset} kind="sandbox_presets" fields={fields} {...sandboxPresetForm} />;
}
