//! Generated agent faces: a 12×12 pixel head built from parts picked by a seed.
//!
//! Pure and deterministic: the same seed always draws the same face. The seed is
//! the session's stable ID (`SessionView.id`), so a rename keeps the face; names
//! stand in for sessions that are gone. `AgentFace.tsx` draws the result, and
//! colors come from the `--face-*` theme tokens plus the face's hue.

/** Grid side in cells. Faces render at whole multiples of it (24px, 36px). */
export const FACE_GRID = 12;

/** What a cell holds: the head's base color, its texture shade, features, or a hard hat. */
export type FaceTone = "fill" | "shade" | "ink" | "hat" | "brim";

/** A worker's hard hat: the hue of its parent's face, or grey without one agent to name. */
export type Hat = number | "grey";

export interface Face {
  /** OKLCH hue in degrees. */
  readonly hue: number;
  /** Per tone, an SVG path of the tone's cells merged into row runs. */
  readonly paths: Readonly<Record<FaceTone, string>>;
}

/** The session's stable ID when it is live, else the name itself. */
export function faceSeed(sessions: readonly { readonly name: string; readonly id: string }[], name: string): string {
  return sessions.find((session) => session.name === name)?.id || name;
}

/** A worker's hat; undefined for a session that is not one. */
export function hatOf(
  sessions: readonly { readonly name: string; readonly id: string }[],
  session: { readonly worker?: { readonly enabled: boolean; readonly parent: string } },
): Hat | undefined {
  if (!session.worker?.enabled) return undefined;
  const { parent } = session.worker;
  const owner = sessions.find(({ name }) => name === parent);
  return owner ? faceFor(owner.id || owner.name).hue : "grey";
}

// Heads are half-widths per row from row 3, mirrored about the vertical axis.
const HEADS: readonly (readonly number[])[] = [
  [3, 4, 5, 5, 5, 5, 4, 3], // round
  [5, 5, 5, 5, 5, 5, 5, 5], // square
  [3, 4, 4, 4, 4, 4, 4, 3], // capsule
  [2, 3, 4, 5, 5, 4, 3, 2], // hexagon
  [5, 5, 5, 5, 5, 4, 3, 2], // shield
  [3, 3, 4, 4, 4, 5, 5, 5], // trapezoid
  [4, 5, 5, 5, 4, 4, 3, 3], // bulb
];
const HEAD_TOP = 3;

// Textures decide which head cells take the shade tone.
const TEXTURES: readonly ((row: number, col: number) => boolean)[] = [
  () => false, // flat
  (row, col) => ((row >> 1) + (col >> 1)) % 2 === 0, // checker in 2×2 blocks: single cells read as noise at 24px
  (row) => row % 2 === 1, // stripes
  (row, col) => row % 3 === 0 && col % 3 === 1, // dots
  (row, col) => (row + col) % 3 === 0, // diagonal
  (row) => row >= 8, // belly
];

type Cells = readonly (readonly [row: number, col: number])[];

// Parts list cells of the left half (columns 0-5); the right half mirrors them.
const EYES: readonly Cells[] = [
  [[6, 3]], // dots
  [
    [5, 3],
    [6, 3],
  ], // tall
  [
    [6, 2],
    [6, 3],
    [6, 4],
    [6, 5],
  ], // visor
  [
    [5, 5],
    [6, 5],
  ], // cyclops
  [[6, 2]], // wide
  [
    [6, 2],
    [6, 3],
  ], // slits
];
const MOUTHS: readonly Cells[] = [
  [], // none
  [
    [8, 4],
    [8, 5],
  ], // line
  [
    [8, 3],
    [9, 3],
    [8, 5],
    [9, 5],
  ], // grille
  [[9, 5]], // dot
];
// Tops sit above the head; a cell listed in `shade` takes the shade tone.
const TOPS: readonly { readonly cells: Cells; readonly shade?: Cells }[] = [
  { cells: [] }, // none
  {
    cells: [
      [1, 5],
      [2, 5],
    ],
    shade: [[0, 5]],
  }, // antenna
  {
    cells: [
      [1, 2],
      [2, 2],
      [2, 3],
      [1, 3],
    ],
  }, // ears
  {
    cells: [
      [0, 1],
      [1, 2],
      [2, 3],
    ],
  }, // horns
  {
    cells: [
      [0, 3],
      [0, 4],
      [1, 5],
      [2, 5],
    ],
  }, // sprout
  {
    cells: [
      [1, 5],
      [2, 4],
      [2, 5],
    ],
  }, // fin
];

// A hard hat in half-widths per row from the top; its last row is the brim, over the head's first.
const HAT: readonly number[] = [2, 3, 4, 5];

/** FNV-1a over UTF-16 code units. */
function hash(text: string): number {
  let h = 2166136261;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

/** Mulberry32: a small, fast PRNG; quality only needs to scatter part choices. */
function random(seed: number): () => number {
  let state = seed;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

function pick<T>(next: () => number, items: readonly T[]): T {
  return items[Math.floor(next() * items.length)]!;
}

/** Merge each row's runs of one tone into a single path. */
function runsPath(grid: readonly (FaceTone | null)[][], tone: FaceTone): string {
  let d = "";
  grid.forEach((row, y) => {
    for (let x = 0; x < FACE_GRID; x++) {
      if (row[x] !== tone) continue;
      const start = x;
      while (x + 1 < FACE_GRID && row[x + 1] === tone) x++;
      d += `M${start} ${y}h${x - start + 1}v1h${start - x - 1}z`;
    }
  });
  return d;
}

const cache = new Map<string, Face>();

/**
 * The face for a seed; `hatted` puts a hard hat in place of what grows on its head. Results
 * are cached: lists redraw the same few faces often.
 */
export function faceFor(seed: string, hatted = false): Face {
  const key = hatted ? `hat ${seed}` : seed;
  const cached = cache.get(key);
  if (cached) return cached;
  // Draw order is part of the contract: reordering picks changes every face.
  const next = random(hash(seed));
  const head = pick(next, HEADS);
  const texture = pick(next, TEXTURES);
  const eyes = pick(next, EYES);
  const mouth = pick(next, MOUTHS);
  const top = pick(next, TOPS);
  const hue = Math.floor(next() * 360);

  const grid: (FaceTone | null)[][] = Array.from({ length: FACE_GRID }, () =>
    Array<FaceTone | null>(FACE_GRID).fill(null),
  );
  const set = (row: number, col: number, tone: FaceTone) => {
    grid[row]![col] = tone;
    grid[row]![FACE_GRID - 1 - col] = tone;
  };
  head.forEach((half, i) => {
    const row = HEAD_TOP + i;
    for (let col = FACE_GRID / 2 - half; col < FACE_GRID / 2; col++)
      set(row, col, texture(row, col) ? "shade" : "fill");
  });
  if (hatted) {
    HAT.forEach((half, row) => {
      for (let col = FACE_GRID / 2 - half; col < FACE_GRID / 2; col++)
        set(row, col, row === HAT.length - 1 ? "brim" : "hat");
    });
  } else {
    for (const [row, col] of top.cells) set(row, col, "fill");
    for (const [row, col] of top.shade ?? []) set(row, col, "shade");
  }
  for (const [row, col] of [...eyes, ...mouth]) set(row, col, "ink");

  const face: Face = {
    hue,
    paths: {
      fill: runsPath(grid, "fill"),
      shade: runsPath(grid, "shade"),
      ink: runsPath(grid, "ink"),
      hat: runsPath(grid, "hat"),
      brim: runsPath(grid, "brim"),
    },
  };
  if (cache.size >= 512) cache.clear();
  cache.set(key, face);
  return face;
}
