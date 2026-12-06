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

export const defaultTheme: Theme = {
  fg: hex("#d3cbb8"),
  bg: hex("#14120e"),
  cursor: hex("#e0b64a"),
  cursorText: hex("#14120e"),
  ansi: [
    "#1a1712",
    "#b85b46",
    "#7b8f4e",
    "#c39440",
    "#6889a6",
    "#99739e",
    "#6e9490",
    "#c2baa6",
    "#5b5549",
    "#c86a50",
    "#9bb066",
    "#e0b64a",
    "#7b9ebd",
    "#ae87b3",
    "#8cb6b1",
    "#efe7d4",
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
