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

/** SlopWorld Basalt's terminal colours, for first paint and when no palette is found. */
export const defaultTheme: Theme = {
  fg: hex("#d4d4d4"),
  bg: hex("#1b1b1b"),
  cursor: hex("#2fa39a"),
  cursorText: hex("#1b1b1b"),
  ansi: [
    "#262626",
    "#d9626b",
    "#8fbf6a",
    "#d9b85c",
    "#5f9fe0",
    "#c27fd0",
    "#4fb8b0",
    "#c8c8c8",
    "#7a7a7a",
    "#f07a83",
    "#a8d684",
    "#f0d27a",
    "#82b8f0",
    "#d69be3",
    "#74d0c8",
    "#f0f0f0",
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
