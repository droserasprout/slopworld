//! Daemon configuration forms and their endpoint-scoped drafts.

import { fromJson, type JsonObject } from "@bufbuild/protobuf";
import type { JSX } from "@solidjs/web";
import { createEffect, createSignal, For, onCleanup, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import type { Hub } from "../../hub/hub";
import { Resource } from "../../hub/resource";
import { type Config, EditableConfigSchema } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { useDialogDraft } from "../../ui/kit/draftGuard";
import { Button, Checkbox, Status, TextArea, TextInput } from "../../ui/kit/Fields";
import { Selector } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { SettingRow } from "./controls";
import { Draft, type Fields } from "./draft";

export interface ConfigField {
  path: string;
  label: string;
  kind?: "number" | "text" | "boolean";
  options?: () => readonly { value: string; label: string }[];
  custom?: boolean;
  read?: (config: Config) => string;
  validate?: (value: string) => string | undefined;
  emptyNumber?: boolean;
  local?: boolean;
  hidden?: boolean;
  factoryValue?: (defaults?: Config) => string | undefined;
  preview?: (value: string) => JSX.Element;
  control?: (value: () => string, edit: (value: string) => void) => JSX.Element;
}

const pathParts = (path: string) =>
  path.split(".").map((part) =>
    part
      .replace(/_([a-z])/g, (_, letter: string) => letter.toUpperCase())
      .replaceAll("~1", ".")
      .replaceAll("~0", "~"),
  );
const keyParts = (path: string) => {
  const parts = pathParts(path);
  if (path.startsWith("daemon.usage_items.")) {
    parts[2] = path.split(".")[2]!.replaceAll("~1", ".").replaceAll("~0", "~");
  }
  return parts;
};

function configValue(config: Config | undefined, path: string): unknown {
  return keyParts(path).reduce<unknown>(
    (parent, segment) => (parent as Record<string, unknown> | undefined)?.[segment],
    config,
  );
}

export function configFields(config: Config, descriptors: readonly ConfigField[]): Fields {
  return Object.fromEntries(
    descriptors.map(({ path, read }) => [path, read ? read(config) : String(configValue(config, path) ?? "")]),
  );
}

function configDefaults(config: Config | undefined, fields: readonly ConfigField[]): Fields {
  return Object.fromEntries(
    fields.flatMap((field) => {
      const raw = field.factoryValue
        ? field.factoryValue(config)
        : !field.local
          ? configValue(config, field.path)
          : undefined;
      return raw === undefined ? [] : [[field.path, String(raw)]];
    }),
  );
}

export function configPatch(changes: Fields, descriptors: readonly ConfigField[]) {
  const values: JsonObject = {};
  const paths: string[] = [];
  for (const [path, value] of Object.entries(changes)) {
    const field = descriptors.find((field) => field.path === path);
    if (field?.local) continue;
    paths.push(path);
    const segments = keyParts(path);
    const key = segments.pop()!;
    const parents = segments.reduce<JsonObject>((part, segment) => {
      if (!Object.hasOwn(part, segment)) part[segment] = Object.create(null);
      return part[segment] as JsonObject;
    }, values);
    const error = field && fieldError(field, value);
    if (error) throw new Error(error);
    if (field?.kind === "boolean") parents[key] = value === "true";
    else if (field?.kind === "number") parents[key] = BigInt(value.trim() || "0").toString();
    else parents[key] = value;
  }
  return { paths, values: fromJson(EditableConfigSchema, values) };
}

export class DaemonSettings {
  readonly config: Resource<Awaited<ReturnType<typeof this.loadConfig>>, "library">;
  readonly drafts = new Map<string, Draft>();

  constructor(readonly hub: Hub) {
    hub.endpointIdentity.subscribe(() => {
      for (const draft of this.drafts.values()) draft.reset();
    });
    // Every accepted settings change ends in a `library` push; refreshing lets drafts see conflicts.
    this.config = new Resource(hub, { load: this.loadConfig, refreshOn: ["library"] });
  }

  private loadConfig(hub: Hub) {
    return hub.call("config", "GET");
  }

  /** Some form holds edits not yet saved. */
  unsaved(): boolean {
    return [...this.drafts.values()].some((draft) => Object.keys(draft.changes()).length > 0);
  }

  draft(key: string): Draft {
    let value = this.drafts.get(key);
    if (!value) {
      value = new Draft();
      this.drafts.set(key, value);
    }
    return value;
  }
}

const settings = new WeakMap<Hub, DaemonSettings>();
export function daemonSettings(hub: Hub): DaemonSettings {
  let state = settings.get(hub);
  if (!state) {
    state = new DaemonSettings(hub);
    settings.set(hub, state);
  }
  return state;
}

export function DaemonForm(props: {
  id: string;
  fields: readonly ConfigField[];
  save?: (changes: Fields, apply: (changes?: Fields) => Promise<unknown>) => Promise<unknown>;
  afterSave?: (changes: Fields) => void;
  body?: (bind: (path: string) => FieldBinding) => JSX.Element;
}) {
  const state = daemonSettings(useApp().hub);
  const draft = state.draft(props.id);
  const config = useValue(state.config.value);
  const status = useValue(state.hub.status);
  const loading = useValue(state.config.loading);
  const loadError = useValue(state.config.error);
  onSettled(() => state.config.retain());
  // Intended reset from a source: each load rebases the shared draft's edits and conflicts.
  createEffect(
    () => {
      const reply = config();
      const fields = props.fields;
      return reply?.values ? configFields(reply.values, fields) : undefined;
    },
    (values) => {
      if (values) draft.load(values);
    },
  );
  const save = (changes: Fields) => {
    const apply = (values = changes) => {
      const body = configPatch(values, props.fields);
      return body.paths.length ? state.hub.call("configPatch", "PUT", { body }) : Promise.resolve();
    };
    return props.save ? props.save(changes, apply) : apply();
  };
  return (
    <>
      <Status busy={loading()} error={loadError()} />
      <DraftEditor
        draft={draft}
        fields={props.fields}
        defaults={configDefaults(config()?.metadata?.defaults, props.fields)}
        connected={() => status().kind === "connected"}
        loaded={() => !!config()?.values}
        save={save}
        afterSave={props.afterSave}
        reload={() => state.config.refresh()}
        hub={state.hub}
        body={props.body}
      />
    </>
  );
}

function fieldError(field: ConfigField, value: string): string | undefined {
  const text = field.kind === "number" ? value.trim() : value;
  if (field.kind === "number" && !(field.emptyNumber && !text)) {
    if (!/^\d+$/.test(text) || BigInt(text) > 9223372036854775807n) return "Enter a whole, nonnegative number.";
  }
  return field.validate?.(text);
}

/** Rewrite edited whole numbers as the daemon stores them, so its reread is no conflict. */
export function normalizeNumberEdits(draft: Draft, fields: readonly ConfigField[]): void {
  for (const [path, value] of Object.entries(draft.changes())) {
    if (fields.find((field) => field.path === path)?.kind !== "number") continue;
    const text = value.trim();
    if (!/^\d+$/.test(text)) continue;
    const stored = BigInt(text).toString();
    if (stored !== value) draft.edit(path, stored);
  }
}

export function DraftEditor(props: {
  draft: Draft;
  fields: readonly ConfigField[];
  create?: boolean;
  defaults?: Fields;
  connected: () => boolean;
  loaded: () => boolean;
  save: (values: Fields) => Promise<unknown>;
  afterSave?: (changes: Fields) => void;
  reload: () => Promise<void>;
  hub: Hub;
  /** Replaces the default one-row-per-field list, e.g. with a table; actions stay. */
  body?: (bind: (path: string) => FieldBinding) => JSX.Element;
}) {
  const values = useValue(props.draft.values);
  const conflicts = useValue(props.draft.conflicts);
  const busy = useValue(props.draft.saving);
  const [error, setError] = createSignal("");
  const [message, setMessage] = createSignal("");
  const [reloading, setReloading] = createSignal(false);
  const dirty = () => {
    values();
    return Object.keys(props.draft.changes()).length > 0;
  };
  // In a dialog (Edit config.toml), Escape or the close cross asks before dropping edits.
  useDialogDraft(() => Object.keys(props.draft.changes()).length > 0);
  const validation = (field: ConfigField) => {
    values();
    const value = props.create ? values()[field.path] : props.draft.changes()[field.path];
    return value === undefined ? undefined : fieldError(field, value);
  };
  const conflict = (field: ConfigField) =>
    conflicts().includes(field.path)
      ? "Changed on the daemon. Save to apply your value, or discard to keep the daemon value."
      : undefined;
  let revision = 0;
  onCleanup(() => {
    revision++;
  });
  const save = async () => {
    const generation = props.hub.generation;
    const draft = props.draft;
    if (draft.saving.get() || reloading() || !props.connected() || !props.loaded()) return;
    normalizeNumberEdits(draft, props.fields);
    const changes = draft.changes();
    if (!props.create && !Object.keys(changes).length) return;
    if (props.fields.some(validation)) return;
    const request = ++revision;
    const current = () => request === revision && generation === props.hub.generation;
    const submission = draft.beginSave();
    setError("");
    setMessage("");
    try {
      await props.save(changes);
      if (generation !== props.hub.generation) return;
      draft.acknowledge(changes);
      props.afterSave?.(changes);
      await props.reload();
      if (current()) setMessage("Saved.");
    } catch (failure) {
      if (current()) setError(describeError(failure));
    } finally {
      draft.endSave(submission);
    }
  };

  const reload = async () => {
    const request = ++revision;
    const generation = props.hub.generation;
    const current = () => request === revision && generation === props.hub.generation;
    setReloading(true);
    setMessage("");
    setError("");
    try {
      await props.reload();
    } catch (error) {
      if (current()) setError(describeError(error));
    } finally {
      if (request === revision) setReloading(false);
    }
  };

  return (
    <form
      class="settings-group"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      <Show when={!props.loaded() || !props.connected()}>
        <Status>Waiting for the daemon</Status>
      </Show>
      <fieldset class="settings-fields" disabled={!props.loaded() || !props.connected()}>
        <Show when={props.body} keyed>
          {(body) =>
            untrack(() =>
              body((path) => {
                // Bindings are read inside the body's JSX, where they track.
                const field = () => props.fields.find((entry) => entry.path === path);
                return {
                  value: () => values()[path] ?? "",
                  edit: (next) => props.draft.edit(path, next),
                  error: () => {
                    const entry = field();
                    return entry ? (validation(entry) ?? conflict(entry)) : undefined;
                  },
                };
              }),
            )
          }
        </Show>
        <For each={props.body ? [] : props.fields.filter((field) => !field.hidden)} keyed={(field) => field.path}>
          {(entry) => {
            const value = () => values()[entry().path] ?? "";
            const edit = (next: string) => props.draft.edit(entry().path, next);
            const choices = () => entry().options?.() ?? [];
            const [choosingCustom, setChoosingCustom] = createSignal(false);
            const custom = () =>
              entry().custom && (choosingCustom() || !choices().some((choice) => choice.value === value()));
            const fallback = () => props.defaults?.[entry().path];
            const reset = () => {
              const next = fallback();
              if (next === undefined || next === value()) return undefined;
              return () => {
                setChoosingCustom(false);
                edit(next);
              };
            };
            return (
              <SettingRow label={entry().label} reset={reset()} error={validation(entry()) ?? conflict(entry())}>
                <Show
                  when={entry().control}
                  keyed
                  fallback={
                    <Show
                      when={entry().kind === "boolean"}
                      fallback={
                        <Show
                          when={entry().options}
                          fallback={
                            entry().kind === "text" ? (
                              <TextArea
                                label={entry().label}
                                value={value()}
                                rows={entry().path === "text" ? 20 : 5}
                                monospace
                                onInput={edit}
                              />
                            ) : (
                              <TextInput label={entry().label} value={value()} onInput={edit} />
                            )
                          }
                        >
                          <Selector
                            label={entry().label}
                            value={() => (custom() ? "\0custom" : value())}
                            options={[
                              ...choices(),
                              ...(entry().custom ? [{ value: "\0custom", label: "Custom" }] : []),
                            ]}
                            onChange={(next) => {
                              setChoosingCustom(next === "\0custom");
                              edit(next === "\0custom" ? "" : next);
                            }}
                          />
                          <Show when={custom()}>
                            <TextInput label={`Custom ${entry().label}`} value={value()} onInput={edit} />
                          </Show>
                        </Show>
                      }
                    >
                      <Checkbox
                        bare
                        label={entry().label}
                        checked={() => value() === "true"}
                        onChange={(next) => edit(String(next))}
                      />
                    </Show>
                  }
                >
                  {(draw) => draw(value, edit)}
                </Show>
              </SettingRow>
            );
          }}
        </For>
      </fieldset>
      <div class="settings-actions">
        <Button
          kind="primary"
          type="submit"
          disabled={
            !props.connected() ||
            busy() ||
            reloading() ||
            !props.loaded() ||
            (!props.create && !dirty()) ||
            props.fields.some(validation)
          }
        >
          Save
        </Button>
        <Button
          disabled={busy() || !dirty()}
          onClick={() => {
            props.draft.discard();
            setError("");
            setMessage("");
          }}
        >
          Discard
        </Button>
        <Button disabled={!props.connected() || busy() || reloading()} onClick={() => void reload()}>
          Reload
        </Button>
      </div>
      <Status busy={busy()} error={error()}>
        {busy() ? "Saving…" : dirty() || props.create ? "Unsaved changes" : message()}
      </Status>
    </form>
  );
}

/** One draft field as a custom form body sees it (`DraftEditor.body`). */
export interface FieldBinding {
  value(): string;
  edit(value: string): void;
  error(): string | undefined;
}

/** Escape a dynamic map key for the daemon's field-path format. */
export function configKey(key: string): string {
  return key.replaceAll("~", "~0").replaceAll(".", "~1");
}
