//! Catalog selection and daemon draft lifecycle for sandbox and app presets.

import { createEffect, createSignal, For, onCleanup, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import type { Hub } from "../../hub/hub";
import type { Resource } from "../../hub/resource";
import { Value } from "../../hub/value";
import type { CommandPreset, PresetsReply, SandboxPreset } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "../../ui/kit/Fields";
import { confirmDialog, promptText } from "../../ui/kit/prompts";
import { Selector, type SelectorOption } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { type ConfigField, DraftEditor, daemonSettings } from "./ConfigPage";
import { SettingRow } from "./controls";
import type { Fields } from "./draft";
import { presetHierarchy } from "./presetHierarchy";
import { presetWarning } from "./presetWarnings";

/** A read-only preset that lives inside another, with the rows its view shows. */
export interface NestedPreset {
  readonly name: string;
  readonly rows: readonly { label: string; value: string; mono?: boolean }[];
}

const NESTED = "/";

/** A preset to select when its page opens, as the Library's Edit asks (`ModOptions.OpenSandboxPreset`). */
export const presetRequest = new Value<{ kind: "sandbox_presets" | "app_presets"; name: string } | null>(null);

type Definition = NonNullable<RequestOf<"preset", "PUT">["definition"]>;
type Preset = SandboxPreset | CommandPreset;

export function lines(value: string): string[] {
  return value
    .split("\n")
    .map((line) => line.trim())
    .filter(Boolean);
}

/**
 * Save a preset's edited fields. The PUT replaces the whole definition, so the edits
 * go onto the daemon's current preset rather than the one the form loaded: a field
 * another client or a hand edit changed since then survives. The Value is read
 * directly because a signal may still lag the refresh.
 */
export async function savePresetChanges<T extends Preset>(
  hub: Hub,
  presets: Resource<PresetsReply>,
  editor: {
    kind: "sandbox_presets" | "app_presets";
    entries: (catalog: PresetsReply) => readonly T[];
    fieldsOf: (entry: T | undefined) => Fields;
    definition: (entry: T | undefined, fields: Fields) => Definition;
  },
  name: string,
  changes: Fields,
): Promise<void> {
  const current = () => {
    const reply = presets.value.get();
    return reply ? editor.entries(reply).find((entry) => entry.name === name) : undefined;
  };
  const generation = requireConnection(hub);
  const existed = !!current();
  await presets.refresh();
  requireConnection(hub, generation);
  const failure = presets.error.get();
  if (failure) throw new Error(failure);
  const entry = current();
  if (existed && !entry) throw new Error("This preset was removed on the daemon. Reload to see the current list.");
  await hub.call("preset", "PUT", {
    params: { kind: editor.kind, name },
    body: { definition: editor.definition(entry, { ...editor.fieldsOf(entry), ...changes }) },
  });
}

export function PresetEditor<T extends Preset>(props: {
  kind: "sandbox_presets" | "app_presets";
  newPreset: Value<boolean>;
  entries: (catalog: PresetsReply) => readonly T[];
  fields: readonly ConfigField[];
  fieldsOf: (entry: T | undefined) => Fields;
  definition: (entry: T | undefined, fields: Fields) => Definition;
  /**
   * Presets nested under an entry, such as an app's launch variants (`app/variant`).
   * An entry with any opens a submenu in the selector: nested presets first, then the
   * entry itself as `bareLabel`. A nested preset is shown read-only; it is edited
   * through its parent.
   */
  nested?: (entry: T) => readonly NestedPreset[];
  bareLabel?: string;
}) {
  const {
    hub,
    services: {
      launchCatalog: { presets },
    },
  } = useApp();
  const catalog = useValue(presets.value);
  const loading = useValue(presets.loading);
  const error = useValue(presets.error);
  const status = useValue(hub.status);
  const newPreset = useValue(props.newPreset);
  // `app` or `app/variant`; actions and drafts always use the parent name.
  const [choice, select] = createSignal("");
  const selected = () => choice().split(NESTED)[0]!;
  const nestedName = () => (choice().includes(NESTED) ? choice().slice(choice().indexOf(NESTED) + 1) : "");
  const [newNames, setNewNames] = createSignal<string[]>([]);
  const [actionError, setActionError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const online = () => status().kind === "connected" && !!catalog();
  const entries = () => (catalog() ? props.entries(catalog()!) : []);
  const find = (name: string) => entries().find((entry) => entry.name === name);
  const exists = (name: string) => !!find(name) || newNames().includes(name);
  const catalogWarning = (name: string, draft?: Fields) => {
    const selected = find(name);
    if (props.kind !== "sandbox_presets") return;
    const entry = catalog()?.presets.find((preset) => preset.name === selected?.name) ?? { name, requires: [] };
    return presetWarning(
      draft
        ? {
            name,
            requires: lines(draft.requires ?? ""),
            escapes: draft.escapes,
            warningLevel: draft.warningLevel,
            tmux: draft.tmux === "true",
            daemonConfig: draft.daemonConfig === "true",
          }
        : entry,
      catalog()?.presets ?? [],
    );
  };
  const groups = () =>
    [true, false].map((system) => ({
      title: system ? "System" : "User",
      options: presetHierarchy(
        entries()
          .filter((entry) => (entry.source === "system") === system)
          .map((entry) => ({ name: entry.name, requires: "requires" in entry ? entry.requires : [] })),
      ).flatMap(({ entry, depth }): SelectorOption<string>[] => {
        if (!entry.name) return [];
        const warning = catalogWarning(entry.name);
        const label = `${"  ".repeat(depth)}${entry.name}`;
        const nested = props.nested?.(find(entry.name)!) ?? [];
        if (nested.length === 0) return [{ value: entry.name, label, tone: warning?.tone, tip: warning?.details }];
        const name = entry.name;
        return [
          {
            label,
            tone: warning?.tone,
            tip: warning?.details,
            children: () => [
              ...nested.map((item) => ({ value: `${name}${NESTED}${item.name}`, label: item.name })),
              { value: name, label: props.bareLabel ?? name },
            ],
          },
        ];
      }),
    }));
  let revision = 0;
  onCleanup(() => {
    revision++;
  });
  onSettled(() => {
    const release = presets.retain();
    const take = (request: { kind: string; name: string } | null) => {
      if (!request || request.kind !== props.kind) return;
      presetRequest.set(null);
      select(request.name);
    };
    take(presetRequest.get());
    const stop = presetRequest.subscribe(take);
    return () => {
      stop();
      release();
    };
  });
  const mutate = async (name: string, action: "copy" | "remove", target = name) => {
    const request = ++revision;
    const generation = hub.generation;
    const current = () => request === revision && generation === hub.generation;
    const params = { kind: props.kind, name };
    setBusy(true);
    setActionError("");
    try {
      if (action === "copy") await hub.call("presetCopy", "POST", { params, body: { name: target } });
      else await hub.call("preset", "DELETE", { params });
      if (!current()) return;
      daemonSettings(hub).draft(`${props.kind}/${target}`).discard();
      await presets.refresh();
      if (current()) select(find(target) ? target : "");
    } catch (failure) {
      if (current()) setActionError(describeError(failure));
    } finally {
      if (request === revision) setBusy(false);
    }
  };
  const requestName = (title: string, initial: string, done: (name: string) => void, same?: string) => {
    const generation = hub.generation;
    promptText({
      title,
      initial,
      validate: (name) =>
        /^[a-zA-Z0-9][a-zA-Z0-9_-]*$/.test(name.trim())
          ? exists(name.trim()) && name.trim() !== same
            ? "A preset with this name already exists."
            : null
          : "Start with a letter or number. Use underscores or hyphens to separate words.",
      submit: (name) => {
        if (hub.generation === generation && online()) done(name.trim());
      },
    });
  };
  const startNew = () => {
    const sandbox = props.kind === "sandbox_presets";
    const base = sandbox ? "new-preset" : "new-command";
    let name = base;
    for (let suffix = 2; exists(name); suffix++) name = `${base}-${suffix}`;
    requestName(sandbox ? "New sandbox preset" : "New command preset", name, (chosen) => {
      setNewNames((names) => [...names, chosen]);
      select(chosen);
    });
  };
  createEffect(
    () => newPreset() && online() && !busy(),
    (ready) => {
      if (!ready) return;
      props.newPreset.set(false);
      // An action, like a click: it reads the names taken right now, once.
      untrack(startNew);
    },
  );
  const system = () => find(selected())?.source === "system";
  const reload = async () => {
    const request = ++revision;
    const generation = hub.generation;
    setBusy(true);
    setActionError("");
    try {
      await presets.refresh();
      if (request !== revision || generation !== hub.generation || presets.error.get()) return;
      for (const name of entries().flatMap((entry) => (entry.name ? [entry.name] : []))) {
        daemonSettings(hub).draft(`${props.kind}/${name}`).discard();
      }
    } finally {
      if (request === revision) setBusy(false);
    }
  };
  return (
    <>
      <div class="settings-group">
        <For each={groups()} keyed={(group) => group.title}>
          {(group) => (
            <SettingRow label={`${group().title} presets`}>
              <Selector
                label={`${group().title} presets`}
                value={() =>
                  entries().some(
                    (entry) =>
                      entry.name === selected() && (entry.source === "system") === (group().title === "System"),
                  ) ||
                  (group().title === "User" && newNames().includes(selected()))
                    ? choice()
                    : ""
                }
                options={
                  group().title === "User"
                    ? [
                        ...group().options,
                        ...newNames()
                          .filter((name) => !find(name))
                          .map((name) => ({ value: name, label: name })),
                      ]
                    : group().options
                }
                placeholder="Select preset"
                disabled={busy()}
                onChange={select}
              />
            </SettingRow>
          )}
        </For>
        <div class="settings-actions">
          <Button disabled={!online() || busy()} onClick={startNew}>
            New user preset
          </Button>
          <Button disabled={!online() || busy()} onClick={() => void reload()}>
            Reload presets
          </Button>
          <Show when={selected() && system()}>
            <Button
              disabled={!online() || busy()}
              onClick={() => {
                const name = selected();
                requestName("Copy to user", name, (target) => void mutate(name, "copy", target), name);
              }}
            >
              Copy to user
            </Button>
          </Show>
          <Show when={selected() && !system()}>
            <Button
              kind="danger"
              disabled={!online() || busy()}
              onClick={() => {
                const name = selected();
                const generation = hub.generation;
                confirmDialog(
                  `Remove the user definition for ${name}?`,
                  () => {
                    if (generation !== hub.generation || !online()) return;
                    if (!find(name)) {
                      setNewNames((names) => names.filter((entry) => entry !== name));
                      daemonSettings(hub).draft(`${props.kind}/${name}`).discard();
                      select("");
                    } else void mutate(name, "remove");
                  },
                  true,
                );
              }}
            >
              {find(selected())?.source === "override" ? "Reset to system" : "Remove"}
            </Button>
          </Show>
        </div>
        <Status busy={loading() || busy()} error={actionError() || error()} />
      </div>
      <Show
        when={
          nestedName() && find(selected())
            ? props.nested?.(find(selected())!).find((item) => item.name === nestedName())
            : undefined
        }
        keyed
      >
        {(item) => (
          <NestedView
            parent={selected()}
            item={item}
            system={find(selected())?.source === "system"}
            open={() => select(selected())}
          />
        )}
      </Show>
      <Show when={nestedName() ? "" : selected()} keyed>
        {(name) => {
          const draft = daemonSettings(hub).draft(`${props.kind}/${name}`);
          createEffect(
            () => find(name),
            (entry) => draft.load(props.fieldsOf(entry)),
          );
          const values = useValue(draft.values);
          const warning = () => catalogWarning(name, system() ? undefined : values());
          const defaults = Object.fromEntries(
            Object.entries(props.fieldsOf(undefined)).filter(([key]) => key !== "cmd"),
          );
          return (
            <>
              <h3 data-tone={warning()?.tone}>{name}</h3>
              <Show when={warning()?.details}>
                {(details) => (
                  <p class="settings-warning" data-tone={warning()?.tone}>
                    {details()}
                  </p>
                )}
              </Show>
              <Show
                when={find(name)?.source === "system"}
                fallback={
                  <DraftEditor
                    hub={hub}
                    draft={draft}
                    fields={props.fields}
                    defaults={defaults}
                    connected={() => online() && !busy()}
                    create={newNames().includes(name) && !find(name)}
                    loaded={() => exists(name)}
                    reload={async () => {
                      const generation = hub.generation;
                      const request = revision;
                      await presets.refresh();
                      if (generation === hub.generation && request === revision && find(name)) {
                        setNewNames((names) => names.filter((entry) => entry !== name));
                      }
                    }}
                    save={(changes) => savePresetChanges(hub, presets, props, name, changes)}
                  />
                }
              >
                <dl class="settings-results settings-group">
                  <For each={props.fields}>
                    {(field) => {
                      const value = () => props.fieldsOf(find(name))[field.path] ?? "";
                      return (
                        <div class="settings-result">
                          <dt>{field.label}</dt>
                          <dd>{field.preview ? field.preview(value()) : value() || "—"}</dd>
                        </div>
                      );
                    }}
                  </For>
                </dl>
              </Show>
            </>
          );
        }}
      </Show>
    </>
  );
}

/** A nested preset's read-only view, with a way back to the parent that owns it. */
function NestedView(props: { parent: string; item: NestedPreset; system: boolean; open: () => void }) {
  const note = () =>
    props.system
      ? "Part of a system app. Copy the app to user presets to change its variants."
      : "Edit this variant in its app.";
  return (
    <>
      <h3>{`${props.parent}${NESTED}${props.item.name}`}</h3>
      <dl class="settings-results settings-group">
        <For each={props.item.rows}>
          {(row) => (
            <div class="settings-result">
              <dt>{row.label}</dt>
              <dd class={row.mono ? "settings-mono" : undefined}>{row.value || "—"}</dd>
            </div>
          )}
        </For>
      </dl>
      <div class="settings-actions">
        <span>{note()}</span>
        <Button onClick={props.open}>{`Open ${props.parent}`}</Button>
      </div>
    </>
  );
}
