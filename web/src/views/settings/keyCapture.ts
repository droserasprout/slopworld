//! Interpret one key press while the shortcut editor owns keyboard focus.

import { chordOf, normalizeChord } from "../../workspace/commands";

export function captureKey(event: KeyboardEvent): string | null | undefined {
  if (event.isComposing || event.repeat || event.key === "Unidentified") return undefined;
  const chord = chordOf(event);
  if (chord === "Escape") return null;
  if (chord === "Ctrl+Shift+Backspace") return "";
  return chord ? normalizeChord(chord) || undefined : undefined;
}
