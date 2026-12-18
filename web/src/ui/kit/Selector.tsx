//! Menu-backed pickers: a selector for one value, with nested options, and a
//! multi-select for several independent toggles. Both open their menu under a
//! button that behaves like a native select.

import { type Accessor, createSignal } from "solid-js";
import { Icon } from "./Icon";
import { closeOverlay, type MenuItem, type MenuTone, openMenuUnder } from "./overlay";

export interface SelectorOption<T> {
  readonly value?: T;
  readonly label: string;
  readonly disabled?: boolean;
  readonly tip?: string;
  readonly tone?: MenuTone;
  /** Opens a nested list instead of choosing a value. */
  readonly children?: () => readonly SelectorOption<T>[];
  /** An action row: runs instead of choosing a value. */
  readonly run?: () => void;
  /** A typed entry: Enter chooses what `choose` makes of the text. */
  readonly input?: {
    readonly placeholder: string;
    validate?(text: string): string | null;
    choose(text: string): T;
  };
}

/** A button showing the current choice that opens its options under itself. */
export function Selector<T>(props: {
  value: Accessor<T>;
  options: readonly SelectorOption<T>[] | (() => readonly SelectorOption<T>[]);
  onChange: (value: T) => void;
  /** Shown when no option matches the value, e.g. a custom or missing preset. */
  placeholder?: string;
  disabled?: boolean;
  tip?: string;
  label?: string;
}) {
  const options = () => (typeof props.options === "function" ? props.options() : props.options);
  const find = (list: readonly SelectorOption<T>[]): SelectorOption<T> | undefined => {
    for (const option of list) {
      if (option.children) {
        const found = find(option.children());
        if (found) return found;
      } else if (!option.run && !option.input && Object.is(option.value, props.value())) return option;
    }
    return undefined;
  };
  const current = () => find(options())?.label ?? props.placeholder ?? String(props.value() ?? "");
  const items = (list: readonly SelectorOption<T>[]): MenuItem[] =>
    list.map((option) => {
      const base = { label: option.label, disabled: option.disabled, tip: option.tip, tone: option.tone };
      const typed = option.input;
      if (typed) {
        return {
          ...base,
          input: {
            placeholder: typed.placeholder,
            validate: typed.validate,
            submit: (text: string) => props.onChange(typed.choose(text)),
          },
        };
      }
      if (option.run) return { ...base, run: option.run };
      return {
        ...base,
        checked: option.children ? undefined : Object.is(option.value, props.value()),
        children: option.children ? () => items(option.children!()) : undefined,
        run: option.children ? undefined : () => props.onChange(option.value as T),
      };
    });
  return (
    <MenuButton
      text={current()}
      title={props.tip ?? find(options())?.tip ?? current()}
      tone={find(options())?.tone}
      label={props.label}
      disabled={props.disabled}
      items={() => items(options())}
    />
  );
}

export interface MultiChoice {
  readonly label: string;
  selected(): boolean;
  toggle(): void;
}

/**
 * Several independent toggles behind one control. The summary lists the checked
 * labels, or "None"; Space toggles without closing.
 */
export function MultiSelect(props: {
  choices: () => readonly MultiChoice[];
  summary?: () => string | undefined;
  disabled?: boolean;
  label?: string;
}) {
  const summary = () =>
    props.summary?.() ??
    (props
      .choices()
      .filter((choice) => choice.selected())
      .map((choice) => choice.label)
      .join(", ") ||
      "None");
  return (
    <MenuButton
      text={summary()}
      title={summary()}
      label={props.label}
      disabled={props.disabled}
      items={() =>
        props.choices().map((choice) => ({
          label: choice.label,
          checked: () => choice.selected(),
          run: () => choice.toggle(),
        }))
      }
    />
  );
}

/**
 * Opens `items` under itself on mouse down, like a native select, so a press on an
 * open menu closes it instead of reopening. Enter, Space and Down open it from the
 * keyboard.
 */
function MenuButton(props: {
  text: string;
  title: string;
  tone?: MenuTone;
  label?: string;
  disabled?: boolean;
  items: () => MenuItem[];
}) {
  const [open, setOpen] = createSignal(false);
  // The open menu's id, read synchronously by the next press; the signal only styles.
  let menu: number | null = null;
  const toggle = (el: HTMLElement) => {
    if (menu !== null) {
      closeOverlay(menu);
      return;
    }
    menu = openMenuUnder(el, props.items, {
      onClose: () => {
        menu = null;
        setOpen(false);
      },
    });
    setOpen(true);
  };
  return (
    <button
      type="button"
      class={["input", "selector", { open: open() }]}
      disabled={props.disabled}
      title={props.title}
      data-tone={props.tone}
      aria-label={props.label}
      aria-haspopup="menu"
      aria-expanded={open() ? "true" : "false"}
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.currentTarget.focus();
        toggle(e.currentTarget);
      }}
      onKeyDown={(e) => {
        if (e.key !== "Enter" && e.key !== " " && e.key !== "ArrowDown") return;
        e.preventDefault();
        toggle(e.currentTarget);
      }}
    >
      <span class="selector-value">{props.text}</span>
      <span class="selector-arrow" aria-hidden="true">
        <Icon slot="chevron_down" />
      </span>
    </button>
  );
}
