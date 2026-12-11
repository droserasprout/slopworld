//! Palette matching: space-separated terms, each an order-independent
//! subsequence, scored so head, word-boundary and consecutive matches beat mid-word
//! hits. Higher scores are better; match positions drive highlighting.

// Per matched character.
const BASE = 16; // anywhere
const HEAD = 34; // first character of the text
const BOUNDARY = 28; // after a separator, or a camelCase hump
const CONSECUTIVE = 20; // directly after the previous match

// Per term.
const VERBATIM = 60; // the term is in there whole
const AT_WORD = 40; // and starts a word
const LEAD_MAX = 12; // most a late first character can cost

const NONE = Number.NEGATIVE_INFINITY;

export interface FuzzyMatch {
  readonly score: number;
  /** Sorted, distinct matched positions in the text. */
  readonly hits: readonly number[];
}

/** Lower case, keeping every position: some characters ("İ") have a longer lower case. */
function lowerUnits(text: string): string {
  const lower = text.toLowerCase();
  if (lower.length === text.length) return lower;
  return Array.from(text, (ch) => (ch.toLowerCase().length === ch.length ? ch.toLowerCase() : ch)).join("");
}

/** Null when any query term is missing from `text`. */
export function fuzzyMatch(text: string, query: string): FuzzyMatch | null {
  if (!text) return null;
  const terms = query.split(/[ \t]+/).filter(Boolean);
  if (!terms.length) return { score: 0, hits: [] };
  const lower = lowerUnits(text);
  const hits: number[] = [];
  let score = 0;
  for (const term of terms) {
    const termScore = matchTerm(text, lower, lowerUnits(term), hits);
    if (termScore === NONE) return null;
    score += termScore;
  }
  // A shorter name matching the same query is the more likely answer.
  score -= Math.trunc(text.length / 8);
  return { score, hits: [...new Set(hits)].sort((a, b) => a - b) };
}

/** Split `text` into runs, marking the matched ones, for rendering. */
export function highlightRuns(text: string, hits: readonly number[]): { text: string; hit: boolean }[] {
  const runs: { text: string; hit: boolean }[] = [];
  const set = new Set(hits);
  for (let i = 0; i < text.length; i++) {
    const hit = set.has(i);
    const last = runs.at(-1);
    if (last && last.hit === hit) last.text += text[i];
    else runs.push({ text: text[i]!, hit });
  }
  return runs;
}

// Best subsequence placement of `term`, by dynamic programming over (term index,
// text index). Exact under this scoring; palette strings are short.
function matchTerm(text: string, lower: string, term: string, hits: number[]): number {
  const n = lower.length;
  const m = term.length;
  if (!m) return 0;
  if (m > n) return NONE;
  const best: number[][] = [];
  const from: number[][] = [];
  let prevMax = new Array<number>(n).fill(NONE);
  let prevArg = new Array<number>(n).fill(-1);
  for (let i = 0; i < m; i++) {
    const row = new Array<number>(n).fill(NONE);
    const back = new Array<number>(n).fill(-1);
    const curMax = new Array<number>(n);
    const curArg = new Array<number>(n);
    let runMax = NONE;
    let runArg = -1;
    for (let j = 0; j < n; j++) {
      if (lower[j] === term[i]) {
        const bonus = weight(text, j);
        if (i === 0) {
          row[j] = bonus - Math.min(j, LEAD_MAX);
        } else if (j > 0) {
          // The prefix maximum allows gaps; only the immediately previous position
          // earns the consecutive bonus.
          let candidate = prevMax[j - 1]!;
          let arg = prevArg[j - 1]!;
          const adjacent = best[i - 1]![j - 1]!;
          if (adjacent !== NONE && adjacent + CONSECUTIVE > candidate) {
            candidate = adjacent + CONSECUTIVE;
            arg = j - 1;
          }
          if (candidate !== NONE) {
            row[j] = candidate + bonus;
            back[j] = arg;
          }
        }
      }
      if (row[j]! > runMax) {
        runMax = row[j]!;
        runArg = j;
      }
      curMax[j] = runMax;
      curArg[j] = runArg;
    }
    if (runMax === NONE) return NONE;
    best.push(row);
    from.push(back);
    prevMax = curMax;
    prevArg = curArg;
  }
  let score = prevMax[n - 1]!;
  for (let i = m - 1, j = prevArg[n - 1]!; i >= 0 && j >= 0; i--) {
    hits.push(j);
    j = from[i]![j]!;
  }
  const at = lower.indexOf(term);
  if (at >= 0) {
    score += VERBATIM;
    if (weight(text, at) !== BASE) score += AT_WORD;
  }
  return score;
}

const letterOrDigit = (ch: string) => /[\p{L}\p{N}]/u.test(ch);
const isLower = (ch: string) => ch !== ch.toUpperCase() && ch === ch.toLowerCase();
const isUpper = (ch: string) => ch !== ch.toLowerCase() && ch === ch.toUpperCase();

function weight(text: string, j: number): number {
  if (j === 0) return HEAD;
  const previous = text[j - 1]!;
  if (!letterOrDigit(previous)) return BOUNDARY;
  if (isLower(previous) && isUpper(text[j]!)) return BOUNDARY;
  return BASE;
}
