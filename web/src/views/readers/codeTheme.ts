//! Bat's automatic style follows the terminal palette, as in CodeHighlight.ResolveTheme.

export function codeTheme(engine: string, theme: string): string {
  return theme || (engine === "bat" ? "ansi" : "");
}
