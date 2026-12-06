//! Keyboard events to tmux key names.
//!
//! Named keys and Ctrl/Alt chords go out as tmux key names; printable text goes out
//! literally through the input element so IME composition and layouts work.

export interface KeyChord {
  readonly key: string;
  readonly code: string;
  readonly ctrlKey: boolean;
  readonly altKey: boolean;
  readonly shiftKey: boolean;
  readonly metaKey: boolean;
}

const NAMED: Record<string, string> = {
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  Home: "Home",
  End: "End",
  PageUp: "PPage",
  PageDown: "NPage",
  Delete: "DC",
  Insert: "IC",
  Backspace: "BSpace",
};

/**
 * The tmux key for a chord, or null when the chord is text (sent literally) or
 * belongs to the workspace or the clipboard.
 */
export function mapKey(e: KeyChord, altScreen: boolean): string | null {
  if (e.metaKey) return null;
  const physicalDigit = /^(Digit|Numpad)(\d)$/.exec(e.code)?.[2];
  // Shift bypasses workspace Alt+digit; encode the physical digit, not its shifted symbol.
  if (e.altKey && e.shiftKey && !e.ctrlKey && physicalDigit) return `M-${physicalDigit}`;

  let mod = "";
  if (e.ctrlKey) mod += "C-";
  if (e.altKey) mod += "M-";
  const characterMod = mod;
  const functionKey = /^F([1-9]|1[0-2])$/.test(e.key);
  // Shifted navigation belongs to alternate-screen applications.
  if (e.shiftKey && altScreen && !functionKey) mod += "S-";

  // Alt sends ESC first, as xterm does: Alt+Enter is the newline chord of agent prompts.
  // Ctrl has no Enter or Escape encoding of its own, so it stays plain.
  const alt = e.altKey && !e.ctrlKey ? "M-" : "";
  if (e.key === "Enter") return e.shiftKey ? "S-Enter" : `${alt}Enter`;
  if (e.key === "Escape") return `${alt}Escape`;
  if (e.key === "Tab") {
    if (e.altKey && !e.ctrlKey) return null;
    return characterMod + (e.shiftKey ? "BTab" : "Tab");
  }
  const named = NAMED[e.key];
  if (named) return mod + named;
  if (functionKey) return mod + e.key;

  // Ctrl+V and Ctrl+Shift+C/V belong to the clipboard.
  if (e.ctrlKey && (e.code === "KeyV" || (e.shiftKey && e.code === "KeyC"))) return null;

  if (e.ctrlKey) {
    switch (e.code) {
      case "Space":
        return `${characterMod}@`;
      case "BracketLeft":
        return `${characterMod}[`;
      case "Backslash":
        return `${characterMod}\\`;
      case "BracketRight":
        return `${characterMod}]`;
      case "Digit2":
        if (e.shiftKey) return `${characterMod}@`;
        break;
      case "Digit6":
        if (e.shiftKey) return `${characterMod}^`;
        break;
      case "Minus":
        if (e.shiftKey) return `${characterMod}_`;
        break;
      // xterm sends Ctrl+/ as C-_ (0x1f), undo in readline, nano and emacs.
      case "Slash":
        return `${characterMod}_`;
    }
  }

  const letter = /^Key([A-Z])$/.exec(e.code)?.[1];
  // Ctrl/Alt letters use their unshifted identity.
  if (letter && (e.ctrlKey || e.altKey)) return characterMod + letter.toLowerCase();
  if (e.altKey && !e.ctrlKey && physicalDigit) return `M-${physicalDigit}`;
  return null;
}
