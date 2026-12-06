//! Sandbox preset fields. PresetEditor owns persistence, selection and drafts.

import type { Value } from "../../../hub/value";
import type { SandboxPreset } from "../../../protocol/gen/slopworld_pb";
import type { ConfigField } from "../ConfigPage";
import { options } from "../controls";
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

const fields: readonly ConfigField[] = [
  { path: "description", label: "Description" },
  ...lists.map(([path, label]) => ({ path, label, kind: "text" as const })),
  {
    path: "setenv",
    label: "Environment overrides (NAME=value)",
    kind: "text",
    validate: (text) =>
      lines(text).some((row) => !/^[a-zA-Z_][a-zA-Z0-9_]*=/.test(row)) ? "Use NAME=value on each line." : undefined,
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

export function SandboxSettings(newPreset: Value<boolean>) {
  return (
    <PresetEditor
      newPreset={newPreset}
      kind="sandbox_presets"
      entries={(catalog) => catalog.presets}
      fields={fields}
      fieldsOf={fieldsOf}
      definition={(_, fields) => ({
        case: "sandbox",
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
      })}
    />
  );
}
