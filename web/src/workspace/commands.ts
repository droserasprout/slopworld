//! Command and keybinding registry.
//!
//! Features register commands with stable IDs and default chords. User overrides
//! (preferences) replace a command's chords by ID. The workspace's global key
//! handler resolves a chord to at most one enabled command; terminals forward every
//! other key to the application, so default chords stay on F-keys, Alt and
//! Ctrl+backquote.

/** A palette level entry: a choice that runs, or opens a nested level. */
export interface CommandChoice {
  readonly label: string;
  readonly detail?: string;
  readonly separator?: boolean;
  /** A heading in a menu made from the same entries; the palette leaves it out. */
  readonly heading?: boolean;
  readonly checked?: boolean;
  readonly enabled?: () => boolean;
  readonly children?: () => CommandChoice[];
  run?(): void;
}

export interface Command {
  readonly id: string;
  readonly title: string;
  readonly category?: string;
  /** The palette row when it is not "Category: Title" ("Add…"). */
  readonly label?: string;
  /** The palette heading when it is not the category ("Refresh" for "Agents: Refresh"). */
  readonly group?: string;
  /**
   * Choosing the command opens these as a palette level,
   * such as a task picker. A chord opens the palette at that level; `run` is unused.
   */
  readonly children?: () => CommandChoice[];
  /** Default chords such as "Ctrl+`", "F2", "Alt+Shift+Z". */
  readonly keys?: readonly string[];
  /** Hidden from the palette but still bindable. */
  readonly hidden?: boolean;
  enabled?(): boolean;
  run(): void;
}

const MODIFIERS = ["Ctrl", "Alt", "Shift", "Meta"] as const;

/** Key part of a chord from a KeyboardEvent, layout-independent for letters and digits. */
function keyName(e: KeyboardEvent): string | null {
  const code = e.code;
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  switch (code) {
    case "Backquote":
      return "`";
    case "Minus":
      return "-";
    case "Equal":
      return "=";
    case "BracketLeft":
      return "[";
    case "BracketRight":
      return "]";
    case "Backslash":
      return "\\";
    case "Semicolon":
      return ";";
    case "Quote":
      return "'";
    case "Comma":
      return ",";
    case "Period":
      return ".";
    case "Slash":
      return "/";
    case "Space":
      return "Space";
    case "ControlLeft":
    case "ControlRight":
    case "AltLeft":
    case "AltRight":
    case "ShiftLeft":
    case "ShiftRight":
    case "MetaLeft":
    case "MetaRight":
      return null;
  }
  const named = ["Escape", "Enter", "Tab", "Backspace", "Delete", "Insert", "Home", "End", "PageUp", "PageDown"];
  if (named.includes(e.key)) return e.key;
  if (e.key.startsWith("Arrow")) return e.key.slice(5);
  return e.key.length === 1 ? e.key.toUpperCase() : e.key;
}

export function chordOf(e: KeyboardEvent): string | null {
  const key = keyName(e);
  if (!key) return null;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Meta"].filter(Boolean);
  return [...mods, key].join("+");
}

/**
 * A chord as people read it on buttons, menus and the key-binding page
 *: compact names, not DOM key names.
 */
export function shortcutLabel(chord: string): string {
  const short: Record<string, string> = {
    Escape: "Esc",
    PageUp: "PgUp",
    PageDown: "PgDn",
    Delete: "Del",
    Backquote: "`",
  };
  const { modifiers, key } = chordParts(normalizeChord(chord));
  return [...modifiers, short[key] ?? key].join("+");
}

/** A trailing plus is the key itself ("Ctrl++"), as on a numeric keypad. */
function chordParts(chord: string): { modifiers: string[]; key: string } {
  const plus = /^(?:.*\+)?\s*\+\s*$/.test(chord);
  const parts = chord
    .split("+")
    .map((p) => p.trim())
    .filter(Boolean);
  return { modifiers: plus ? parts : parts.slice(0, -1), key: plus ? "+" : (parts.at(-1) ?? "") };
}

/** Canonical modifier order and key case so user-typed chords compare equal. */
export function normalizeChord(chord: string): string {
  const { modifiers, key } = chordParts(chord);
  const mods = MODIFIERS.filter((m) =>
    modifiers.some((p) => p.toLowerCase() === m.toLowerCase() || (m === "Ctrl" && p.toLowerCase() === "control")),
  );
  const normalKey = key.length === 1 ? key.toUpperCase() : key;
  return [...mods, normalKey].join("+");
}

export class CommandRegistry {
  readonly #commands = new Map<string, Command>();
  #overrides: Readonly<Record<string, readonly string[]>> = {};
  #listeners = new Set<() => void>();

  register(command: Command): () => void {
    this.#commands.set(command.id, command);
    this.#changed();
    return () => {
      if (this.#commands.get(command.id) === command) {
        this.#commands.delete(command.id);
        this.#changed();
      }
    };
  }

  registerAll(commands: readonly Command[]): () => void {
    const offs = commands.map((c) => this.register(c));
    return () => {
      for (const off of offs) off();
    };
  }

  get(id: string): Command | undefined {
    return this.#commands.get(id);
  }

  list(): Command[] {
    return [...this.#commands.values()];
  }

  /** Replace chords per command ID; an empty list unbinds. */
  setOverrides(overrides: Readonly<Record<string, readonly string[]>>): void {
    this.#overrides = overrides;
    this.#changed();
  }

  keysFor(id: string): readonly string[] {
    const keys = this.#overrides[id] ?? this.#commands.get(id)?.keys ?? [];
    return keys.map(normalizeChord);
  }

  /** The enabled command bound to `chord`, if any. */
  resolve(chord: string): Command | null {
    for (const command of this.#commands.values()) {
      if (!this.keysFor(command.id).includes(chord)) continue;
      if (command.enabled && !command.enabled()) continue;
      return command;
    }
    return null;
  }

  run(id: string): boolean {
    const command = this.#commands.get(id);
    if (!command || (command.enabled && !command.enabled())) return false;
    command.run();
    return true;
  }

  subscribe(listener: () => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  #changed(): void {
    for (const listener of [...this.#listeners]) listener();
  }
}
