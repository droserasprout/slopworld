//! Shared settings rows and reset controls. Preference resets remove overrides.

import type { JSX } from "@solidjs/web";
import { type Accessor, Show } from "solid-js";
import { useApp } from "../../app/context";
import { object, type Scope } from "../../app/services/preferences";
import { Checkbox } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { FormRow, Selector, type SelectorOption } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { bounded } from "../../ui/themes/themes";

export function ResetControl(props: { label: string; reset?: () => void }) {
  return (
    <Show when={props.reset}>
      {(reset) => (
        <button
          class="settings-reset"
          type="button"
          title="Reset to default"
          aria-label={`Reset ${props.label} to default`}
          onClick={() => reset()()}
        >
          <Icon slot="discard" />
        </button>
      )}
    </Show>
  );
}

export function SettingRow(props: {
  label: string;
  hint?: string;
  error?: string | null;
  reset?: () => void;
  labelExtra?: JSX.Element;
  children: JSX.Element;
}) {
  return (
    <FormRow class="settings-form-row" label={props.label} hint={props.hint} labelExtra={props.labelExtra}>
      <div class="settings-row-input">
        <div class="settings-control">
          {props.children}
          <Show when={props.error}>
            <small class="field-error">{props.error}</small>
          </Show>
          <Show when={!props.error && props.hint}>
            <small class="field-hint">{props.hint}</small>
          </Show>
        </div>
        <ResetControl label={props.label} reset={props.reset} />
      </div>
    </FormRow>
  );
}

export function controls() {
  const {
    services: { preferences },
  } = useApp();
  const layers = useValue(preferences.layers);
  const read = (scope: Scope, key: string) => layers()[scope][key];
  const set = (scope: Scope, key: string, value: unknown) => preferences.set(scope, key, value);
  const reset = (scope: Scope, key: string) => preferences.reset(scope, key);
  const removeEntry = (scope: Scope, key: string, entry: string) => {
    const next = { ...object(read(scope, key)) };
    delete next[entry];
    if (Object.keys(next).length) set(scope, key, next);
    else reset(scope, key);
  };
  const resetFor = (scope: Scope, key: string, current: unknown, fallback: unknown) =>
    JSON.stringify(current) === JSON.stringify(fallback) ? undefined : () => reset(scope, key);

  return {
    read,
    set,
    reset,
    resetFor,
    removeEntry,
    /** `disabled` greys the row out where it cannot apply; its saved value stays. */
    check: (scope: Scope, key: string, label: string, fallback = false, hint?: string, disabled = false) => {
      const value = () => (typeof read(scope, key) === "boolean" ? read(scope, key) === true : fallback);
      return (
        <SettingRow label={label} hint={hint} reset={disabled ? undefined : resetFor(scope, key, value(), fallback)}>
          <Checkbox
            bare
            label={label}
            checked={value}
            disabled={disabled}
            onChange={(value) => set(scope, key, value)}
          />
        </SettingRow>
      );
    },
    select: (
      scope: Scope,
      key: string,
      label: string,
      options: Accessor<readonly SelectorOption<string>[]>,
      fallback: string,
      hint?: Accessor<string | undefined>,
    ) => {
      const value = () => {
        const current = read(scope, key);
        return typeof current === "string" ? current : fallback;
      };
      return (
        <SettingRow label={label} hint={hint?.()} reset={resetFor(scope, key, value(), fallback)}>
          <Selector label={label} options={options} value={value} onChange={(value) => set(scope, key, value)} />
        </SettingRow>
      );
    },
    text: (scope: Scope, key: string, label: string, hint?: string) => {
      const value = () => String(read(scope, key) ?? "");
      return (
        <SettingRow label={label} hint={hint} reset={resetFor(scope, key, value(), "")}>
          <input
            class="input"
            aria-label={label}
            value={value()}
            onChange={(event) => set(scope, key, event.currentTarget.value.trim())}
          />
        </SettingRow>
      );
    },
    number: (
      scope: Scope,
      key: string,
      label: string,
      fallback: number,
      min: number,
      max: number,
      step = 1,
      hint?: string,
    ) => {
      const value = () => bounded(read(scope, key), min, max, fallback);
      return (
        <SettingRow label={label} hint={hint} reset={resetFor(scope, key, value(), fallback)}>
          <input
            class="input"
            aria-label={label}
            type="number"
            min={min}
            max={max}
            step={step}
            value={value()}
            onChange={(event) => {
              const next = bounded(event.currentTarget.valueAsNumber, min, max, fallback);
              event.currentTarget.value = String(next);
              set(scope, key, next);
            }}
          />
        </SettingRow>
      );
    },
  };
}

export function options(...values: [string, string][]) {
  return () => values.map(([value, label]) => ({ value, label }));
}

export function Group(props: { title: string; scope: Scope | "daemon"; children: JSX.Element }) {
  return (
    <section class="settings-group">
      <h3>{props.title}</h3>
      <p class="settings-scope">
        {props.scope === "shared" ? "Shared across devices" : props.scope === "device" ? "This device" : "Daemon"}
      </p>
      {props.children}
    </section>
  );
}
