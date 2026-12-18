//! Terminal colour scheme.

export type Rgb = readonly [number, number, number];

export interface Theme {
  readonly fg: Rgb;
  readonly bg: Rgb;
  readonly cursor: Rgb;
  readonly cursorText: Rgb;
  readonly ansi: readonly Rgb[];
}

function hex(value: string): Rgb {
  const n = Number.parseInt(value.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** SlopWorld Moss's terminal colours, for first paint and when no palette is found. */
export const defaultTheme: Theme = {
  fg: hex("#d6ceb2"),
  bg: hex("#16170e"),
  cursor: hex("#c3c65a"),
  cursorText: hex("#16170e"),
  ansi: [
    "#1c1d14",
    "#d85a66",
    "#85a055",
    "#c2a84a",
    "#6690a8",
    "#a07a9c",
    "#6b9f8c",
    "#c8bfa4",
    "#857a63",
    "#ea6f7f",
    "#a3bf70",
    "#dcc465",
    "#85afc7",
    "#bc96b8",
    "#8abfaa",
    "#efeed8",
  ].map(hex),
};

export function css([r, g, b]: Rgb): string {
  return `rgb(${Math.round(r)} ${Math.round(g)} ${Math.round(b)})`;
}

/** `#rrggbb` (or `#rgb`) at the given alpha; other CSS colours pass through. */
export function tint(color: string, alpha: number): string {
  const hex = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(color.trim())?.[1];
  if (!hex) return color;
  const full = hex.length === 3 ? [...hex].map((c) => c + c).join("") : hex;
  const [r, g, b] = [0, 2, 4].map((at) => parseInt(full.slice(at, at + 2), 16));
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}
