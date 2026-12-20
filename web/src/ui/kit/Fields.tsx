//! Form primitives. Inputs keep their typed text in the DOM and report changes; the
//! owning form holds the draft (Solid 2: never bind `value` to a committed value
//! while the user is typing — seed once, read on input).

import type { JSX } from "@solidjs/web";
import { type Accessor, Show } from "solid-js";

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
  autofocus?: boolean;
  class?: string;
  onSubmit?: () => void;
  onEscape?: () => void;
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
      ref={(element) => {
        if (props.autofocus) queueMicrotask(() => element.focus());
      }}
      class={["input", "textarea", props.class, { mono: props.monospace }]}
      onKeyDown={(event) => {
        if (event.isComposing) return;
        if (event.key === "Enter" && (event.ctrlKey || event.metaKey) && props.onSubmit) {
          event.preventDefault();
          if (!event.repeat) props.onSubmit();
        } else if (event.key === "Escape" && props.onEscape) {
          event.preventDefault();
          props.onEscape();
        }
      }}
      aria-label={props.label}
      value={props.value ?? props.initial ?? ""}
      rows={props.rows ?? 4}
      placeholder={props.placeholder}
      spellcheck={false}
      onInput={(e) => props.onInput(e.currentTarget.value)}
    />
  );
}

/** A single-value choice; drawn as the kit's menu selector. */
/** A labelled form row with the control right-aligned. */
export function FormRow(props: {
  class?: string;
  label: string;
  hint?: string;
  disabled?: boolean;
  /** Shown after the label text, e.g. a help button. */
  labelExtra?: JSX.Element;
  children: JSX.Element;
}) {
  return (
    <div class={["form-row", props.class, { disabled: props.disabled }]}>
      <span class="form-row-label" title={props.hint}>
        {props.label}
        {props.labelExtra}
      </span>
      <div class="form-row-control">{props.children}</div>
    </div>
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
