//! Form primitives. Inputs keep their typed text in the DOM and report changes; the
//! owning form holds the draft (Solid 2: never bind `value` to a committed value
//! while the user is typing — seed once, read on input).

import { For, Show, type Accessor } from "solid-js";
import type { JSX } from "@solidjs/web";

export function Button(props: {
  kind?: "primary" | "danger" | "plain";
  type?: "button" | "submit";
  disabled?: boolean;
  title?: string;
  onClick?: (e: MouseEvent) => void;
  children: JSX.Element;
}) {
  return (
    <button
      type={props.type ?? "button"}
      class={["btn", props.kind ?? "plain"]}
      disabled={props.disabled}
      title={props.title}
      onClick={(e) => props.onClick?.(e)}>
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
  initial?: string;
  placeholder?: string;
  monospace?: boolean;
  type?: "text" | "password" | "number" | "search";
  onInput: (value: string) => void;
  onEnter?: () => void;
  autofocus?: boolean;
}) {
  return (
    <input
      class={["input", { mono: props.monospace }]}
      type={props.type ?? "text"}
      value={props.initial ?? ""}
      placeholder={props.placeholder}
      spellcheck={false}
      autocomplete="off"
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

export function TextArea(props: { initial?: string; rows?: number; monospace?: boolean; placeholder?: string; onInput: (value: string) => void }) {
  return (
    <textarea
      class={["input", "textarea", { mono: props.monospace }]}
      rows={props.rows ?? 4}
      placeholder={props.placeholder}
      spellcheck={false}
      onInput={(e) => props.onInput(e.currentTarget.value)}>
      {props.initial ?? ""}
    </textarea>
  );
}

export function Select<T extends string>(props: {
  value: Accessor<T>;
  options: readonly { value: T; label: string }[];
  onChange: (value: T) => void;
}) {
  return (
    <select class="input select" onChange={(e) => props.onChange(e.currentTarget.value as T)}>
      <For each={props.options}>
        {(option) => (
          <option value={option.value} selected={option.value === props.value()}>
            {option.label}
          </option>
        )}
      </For>
    </select>
  );
}

export function Checkbox(props: { checked: Accessor<boolean>; label: string; onChange: (value: boolean) => void }) {
  return (
    <label class="checkbox">
      <input type="checkbox" checked={props.checked()} onChange={(e) => props.onChange(e.currentTarget.checked)} />
      <span>{props.label}</span>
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
