//! App preset fields and launch feature toggles.

import { For, Show } from "solid-js";
import { useApp } from "../../../app/context";
import type { Value } from "../../../hub/value";
import type { CommandFeature } from "../../../protocol/gen/slopworld_pb";
import { ChoiceList } from "../../../ui/kit/ChoiceList";
import { Button, Checkbox, Field, TextInput } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import type { ConfigField } from "../ConfigPage";
import { options } from "../controls";
import { lines, PresetEditor } from "../PresetEditor";

type Feature = Pick<CommandFeature, "name" | "description" | "enabled" | "args" | "settings">;

function features(text: string): Feature[] {
  return text ? (JSON.parse(text) as Feature[]) : [];
}

/** The daemon repeats these checks and also refuses enabled features that disagree. */
function featureError(text: string): string | undefined {
  const entries = features(text);
  const names = new Set(entries.map(({ name }) => name));
  if (entries.some(({ name }) => !/^[a-zA-Z0-9][a-zA-Z0-9_-]*$/.test(name)))
    return "Feature names start with a letter or number and can include underscores or hyphens.";
  if (names.size !== entries.length) return "Feature names must be unique.";
  for (const { name, settings } of entries) {
    if (!settings?.trim()) continue;
    let value: unknown;
    try {
      value = JSON.parse(settings);
    } catch {
      return `Settings of ${name} are not valid JSON.`;
    }
    if (typeof value !== "object" || value === null || Array.isArray(value))
      return `Settings of ${name} must be a JSON object.`;
  }
}

function FeatureList(props: { value: string }) {
  return (
    <Show when={features(props.value).length} fallback={<span>—</span>}>
      <ul class="settings-feature-list">
        <For each={features(props.value)} keyed={false}>
          {(feature) => (
            <li title={[feature().args, feature().settings].filter(Boolean).join(" ")}>
              <Checkbox
                checked={() => feature().enabled !== false}
                label={feature().description ? `${feature().name}: ${feature().description}` : feature().name}
                disabled
                onChange={() => {}}
              />
            </li>
          )}
        </For>
      </ul>
    </Show>
  );
}

function Features(props: { value: () => string; edit: (value: string) => void }) {
  const entries = () => features(props.value());
  const attributes = [
    ["name", "Name"],
    ["description", "Description"],
    ["args", "Extra arguments"],
    ["settings", "Settings (JSON object)"],
  ] as const;
  const update = (index: number, change: Partial<Feature>) => {
    props.edit(JSON.stringify(entries().map((entry, at) => (at === index ? { ...entry, ...change } : entry))));
  };
  return (
    <>
      <For each={entries()} keyed={false}>
        {(entry, index) => (
          <fieldset class="settings-fields settings-feature">
            <legend>
              <Checkbox
                checked={() => entry().enabled !== false}
                label={entry().name || "New feature"}
                onChange={(enabled) => update(index, { enabled })}
              />
            </legend>
            <For each={attributes}>
              {([key, label]) => (
                <Field label={label}>
                  <TextInput
                    value={entry()[key] ?? ""}
                    onInput={(value) => update(index, { [key]: key === "name" ? value.trim() : value || undefined })}
                  />
                </Field>
              )}
            </For>
            <Button onClick={() => props.edit(JSON.stringify(entries().filter((_, at) => at !== index)))}>
              Remove feature
            </Button>
          </fieldset>
        )}
      </For>
      <Button onClick={() => props.edit(JSON.stringify([...entries(), { name: "", enabled: true }]))}>
        Add feature
      </Button>
    </>
  );
}

export function AppPresetsSettings(newPreset: Value<boolean>) {
  const {
    services: { launchCatalog },
  } = useApp();
  const catalog = useValue(launchCatalog.presets.value);
  const fields: readonly ConfigField[] = [
    { path: "kind", label: "Kind", options: options(["agent", "Agent"], ["shell", "Shell"]) },
    { path: "description", label: "Description" },
    { path: "cmd", label: "Command line", validate: (value) => (value.trim() ? undefined : "Enter a command line.") },
    {
      path: "sandbox",
      label: "Sandbox dependencies",
      control: (value, edit) => {
        const choices = () => {
          const selected = lines(value());
          const available = (catalog()?.presets ?? []).flatMap(({ name, description }) =>
            name && name !== "global" ? [{ key: name, label: name, tip: description }] : [],
          );
          return [
            ...available,
            ...selected
              .filter((key) => !available.some((item) => item.key === key))
              .map((key) => ({ key, label: key, tip: "Unavailable" })),
          ].map((item) => ({ ...item, on: selected.includes(item.key) }));
        };
        return (
          <ChoiceList
            choices={choices()}
            empty="No sandbox presets available."
            onChange={(key, enabled) => {
              const selected = lines(value());
              edit((enabled ? [...selected, key] : selected.filter((name) => name !== key)).join("\n"));
            }}
          />
        );
      },
    },
    {
      path: "settingsFlag",
      label: "Settings flag",
      validate: (value) => (/\s/.test(value.trim()) ? "Enter one flag, such as --settings." : undefined),
    },
    {
      path: "features",
      label: "Features",
      control: (value, edit) => <Features value={value} edit={edit} />,
      preview: (value) => <FeatureList value={value} />,
      validate: featureError,
    },
  ];
  return (
    <PresetEditor
      newPreset={newPreset}
      kind="app_presets"
      entries={(catalog) => catalog.commands}
      fields={fields}
      fieldsOf={(entry) => ({
        kind: entry?.kind ?? "agent",
        description: entry?.description ?? "",
        cmd: entry?.cmd ?? "",
        sandbox: entry?.sandbox.join("\n") ?? "",
        settingsFlag: entry?.settingsFlag ?? "",
        features: JSON.stringify(
          entry?.features.map(({ name, description, enabled, args, settings }) => ({
            name,
            description,
            enabled: enabled !== false,
            args,
            settings,
          })) ?? [],
        ),
      })}
      definition={(_, fields) => ({
        case: "command",
        value: {
          kind: fields.kind,
          description: fields.description,
          cmd: fields.cmd,
          sandbox: lines(fields.sandbox ?? ""),
          settingsFlag: fields.settingsFlag?.trim() || undefined,
          features: features(fields.features ?? ""),
        },
      })}
    />
  );
}
