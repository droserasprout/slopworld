//! Form primitives. Inputs keep their typed text in the DOM and report changes; the
//! owning form holds the draft (Solid 2: never bind `value` to a committed value
//! while the user is typing — seed once, read on input).

import type { JSX } from "@solidjs/web";
import { type Accessor, Show } from "solid-js";
import { Selector } from "./Selector";

export function Button(props: {
  kind?: "primary" | "danger" | "plain";
  type?: "button" | "submit";
  disabled?: boolean;
  title?: string;
  onClick?: (e: MouseEvent & { currentTarget: HTMLButtonElement }) => void;
  children: JSX.Element;
}) {
  return (
    <button
      type={props.type ?? "button"}
      class={["btn", props.kind ?? "plain"]}
      disabled={props.disabled}
      title={props.title}
      onClick={(e) => props.onClick?.(e)}
    >
      {props.children}
    </button>
  );
}

export function Field(props: { label: string; hint?: string; error?: string | null; children: JSX.Element }) {
  return (
    <label class={["field", { invalid: !!props.error }]}>
      <span class="field-label">{props.label}</span>
      {props.children}
      <Show when={props.error}>
        <span class="field-error">{props.error}</span>
      </Show>
      <Show when={!props.error && props.hint}>
        <span class="field-hint">{props.hint}</span>
      </Show>
    </label>
  );
}

export function TextInput(props: {
  label?: string;
  initial?: string;
  value?: string;
  placeholder?: string;
  monospace?: boolean;
  type?: "text" | "password" | "number" | "search";
  onInput: (value: string) => void;
  onEnter?: () => void;
  autofocus?: boolean;
  disabled?: boolean;
}) {
  return (
    <input
      class={["input", { mono: props.monospace }]}
      type={props.type ?? "text"}
      aria-label={props.label}
      value={props.value ?? props.initial ?? ""}
      placeholder={props.placeholder}
      spellcheck={false}
      autocomplete="off"
      disabled={props.disabled}
      ref={(el) => {
        if (props.autofocus) queueMicrotask(() => el.focus());
      }}
      onInput={(e) => props.onInput(e.currentTarget.value)}
      onKeyDown={(e) => {
        if (e.key === "Enter" && props.onEnter) {
          e.preventDefault();
          props.onEnter();
        }
      }}
    />
  );
}

export function TextArea(props: {
  label?: string;
  initial?: string;
  value?: string;
  rows?: number;
  monospace?: boolean;
  placeholder?: string;
  onInput: (value: string) => void;
}) {
  return (
    <textarea
      class={["input", "textarea", { mono: props.monospace }]}
      aria-label={props.label}
      value={props.value ?? props.initial ?? ""}
      rows={props.rows ?? 4}
      placeholder={props.placeholder}
      spellcheck={false}
      onInput={(e) => props.onInput(e.currentTarget.value)}
    />
  );
}

/** A single-value choice; drawn as the kit's menu selector (`UiSelector`). */
export function Select<T extends string>(props: {
  value: Accessor<T>;
  options: readonly { value: T; label: string; disabled?: boolean; tip?: string }[];
  onChange: (value: T) => void;
  disabled?: boolean;
  placeholder?: string;
}) {
  return (
    <Selector
      value={props.value}
      options={props.options}
      onChange={props.onChange}
      disabled={props.disabled}
      placeholder={props.placeholder}
    />
  );
}

export function Checkbox(props: {
  checked: Accessor<boolean>;
  label: string;
  bare?: boolean;
  disabled?: boolean;
  title?: string;
  onChange: (value: boolean) => void;
}) {
  return (
    <label class="checkbox" title={props.title}>
      <input
        type="checkbox"
        aria-label={props.bare ? props.label : undefined}
        checked={props.checked()}
        disabled={props.disabled}
        onChange={(e) => props.onChange(e.currentTarget.checked)}
      />
      <Show when={!props.bare}>
        <span>{props.label}</span>
      </Show>
    </label>
  );
}

/** A small async-operation status line for dialogs and views. */
export function Status(props: { busy?: boolean; error?: string | null; children?: JSX.Element }) {
  return (
    <Show when={props.busy || props.error || props.children}>
      <div class={["status-line", { error: !!props.error }]}>
        <Show when={props.busy}>
          <span class="spinner" aria-hidden="true" />
        </Show>
        {props.error ?? props.children}
      </div>
    </Show>
  );
}

export function EmptyState(props: { children: JSX.Element }) {
  return <div class="empty-state">{props.children}</div>;
}
