//! App preset fields and named launch variants.

import { For, Show } from "solid-js";
import { useApp } from "../../../app/context";
import type { Value } from "../../../hub/value";
import type { CommandPreset, CommandVariant } from "../../../protocol/gen/slopworld_pb";
import { Button, Field, TextInput } from "../../../ui/kit/Fields";
import { ChoiceList } from "../../../ui/kit/Selector";
import { useValue } from "../../../ui/reactive";
import type { ConfigField } from "../ConfigPage";
import { options } from "../controls";
import { lines, type NestedPreset, PresetEditor } from "../PresetEditor";

type Variant = Pick<CommandVariant, "name" | "description" | "cmd" | "args">;

function variants(text: string): Variant[] {
  return text ? (JSON.parse(text) as Variant[]) : [];
}

function variantError(text: string): string | undefined {
  const entries = variants(text);
  const names = new Set(entries.map(({ name }) => name));
  if (entries.some(({ name }) => !/^[a-zA-Z0-9][a-zA-Z0-9_-]*$/.test(name)))
    return "Variant names start with a letter or number and can include underscores or hyphens.";
  if (names.size !== entries.length) return "Variant names must be unique.";
}

/** Variants: recommended, then by name. */
function ordered<V extends { name: string }>(list: readonly V[]): V[] {
  return [...list].sort(
    (a, b) => Number(b.name === "recommended") - Number(a.name === "recommended") || a.name.localeCompare(b.name),
  );
}

/** A variant as its own preset view, resolved like the daemon (`CommandInfo.Resolve`). */
function variantPreset(app: CommandPreset, variant: CommandVariant): NestedPreset {
  const base = (variant.cmd ?? app.cmd ?? "").trim();
  const args = (variant.args ?? "").trim();
  return {
    name: variant.name,
    rows: [
      { label: "Description", value: variant.description ?? app.description ?? "" },
      { label: "Command", value: base + (variant.cmd === undefined ? "  (from the app)" : ""), mono: true },
      { label: "Extra arguments", value: args, mono: true },
      { label: "Resolved command line", value: args ? `${base} ${args}` : base, mono: true },
    ],
  };
}

function VariantList(props: { value: string }) {
  return (
    <Show when={variants(props.value).length} fallback={<span>—</span>}>
      <span>
        {ordered(variants(props.value))
          .map(({ name }) => name)
          .join(", ")}
      </span>
    </Show>
  );
}

function Variants(props: { value: () => string; edit: (value: string) => void }) {
  const entries = () => variants(props.value());
  const attributes = [
    ["name", "Name"],
    ["description", "Description"],
    ["cmd", "Command override"],
    ["args", "Extra arguments"],
  ] as const;
  const update = (index: number, key: keyof Variant, value: string) => {
    props.edit(
      JSON.stringify(
        entries().map((entry, at) =>
          at === index ? { ...entry, [key]: key === "name" ? value.trim() : value || undefined } : entry,
        ),
      ),
    );
  };
  return (
    <>
      <For each={entries()} keyed={false}>
        {(entry, index) => (
          <fieldset class="settings-fields settings-variant">
            <legend>{entry().name || "New variant"}</legend>
            <For each={attributes}>
              {([key, label]) => (
                <Field label={label}>
                  <TextInput value={entry()[key] ?? ""} onInput={(value) => update(index, key, value)} />
                </Field>
              )}
            </For>
            <Button onClick={() => props.edit(JSON.stringify(entries().filter((_, at) => at !== index)))}>
              Remove variant
            </Button>
          </fieldset>
        )}
      </For>
      <Button onClick={() => props.edit(JSON.stringify([...entries(), { name: "" }]))}>Add variant</Button>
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
      path: "variants",
      label: "Variants",
      control: (value, edit) => <Variants value={value} edit={edit} />,
      preview: (value) => <VariantList value={value} />,
      validate: variantError,
    },
  ];
  return (
    <PresetEditor
      newPreset={newPreset}
      kind="app_presets"
      entries={(catalog) => catalog.commands}
      fields={fields}
      nested={(app) => ordered(app.variants).map((variant) => variantPreset(app, variant))}
      bareLabel="vanilla"
      fieldsOf={(entry) => ({
        kind: entry?.kind ?? "agent",
        description: entry?.description ?? "",
        cmd: entry?.cmd ?? "",
        sandbox: entry?.sandbox.join("\n") ?? "",
        variants: JSON.stringify(
          entry?.variants.map(({ name, description, cmd, args }) => ({ name, description, cmd, args })) ?? [],
        ),
      })}
      definition={(_, fields) => ({
        case: "command",
        value: {
          kind: fields.kind,
          description: fields.description,
          cmd: fields.cmd,
          sandbox: lines(fields.sandbox ?? ""),
          variants: variants(fields.variants ?? ""),
        },
      })}
    />
  );
}
