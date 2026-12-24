//! The structure of a unified Git patch: what each line is, and which stretches of code
//! belong to which file. Colors belong to `patchHighlight.ts`.

export type PatchLineKind = "header" | "hunk" | "context" | "added" | "deleted" | "note";

interface PatchLine {
  readonly from: number;
  readonly to: number;
  readonly kind: PatchLineKind;
}

/** Consecutive code lines of one hunk, small enough to parse at once. */
export interface PatchSection {
  /** The file's path as the patch names it; only its file name is reliable. */
  readonly path: string;
  /** Marker columns before the code: one, or one per parent in a merge's combined diff. */
  readonly markers: number;
  readonly from: number;
  readonly to: number;
  /** Indexes into `Patch.lines`. */
  readonly first: number;
  readonly end: number;
}

export interface Patch {
  readonly lines: readonly PatchLine[];
  readonly sections: readonly PatchSection[];
}

/** A longer hunk (a big new file) is cut, so scrolling to it parses a bounded amount. */
const SECTION_LINES = 3000;
const SECTION_CHARS = 256 * 1024;

/** The path in a `---` or `+++` line; Git quotes unusual names and ends spaced ones with a tab. */
function headerPath(line: string): string | undefined {
  const name = line.slice(4).replace(/\t$/, "");
  if (name === "/dev/null") return undefined;
  return name.startsWith('"') ? name.slice(1, -1) : name;
}

/** Parse a patch's lines, without their separators, at the offsets CodeMirror gives them. */
export function parsePatch(texts: Iterable<string>): Patch {
  const lines: PatchLine[] = [];
  const sections: PatchSection[] = [];
  let path = "";
  /** Marker columns of the open hunk; 0 between hunks, where headers are. */
  let markers = 0;
  let first = -1;
  const close = () => {
    if (first >= 0)
      sections.push({ path, markers, from: lines[first]!.from, to: lines.at(-1)!.to, first, end: lines.length });
    first = -1;
  };
  let from = 0;
  for (const text of texts) {
    const to = from + text.length;
    const hunk = /^(@@+) -/.exec(text);
    let kind: PatchLineKind;
    if (hunk) {
      close();
      markers = hunk[1]!.length - 1;
      kind = "hunk";
    } else if (markers && text.startsWith("\\")) {
      kind = "note";
    } else if (markers && /^(?:[ +-]|\r?$)/.test(text)) {
      // `diff.suppressBlankEmpty` leaves an unchanged empty line without its marker.
      const marks = text.slice(0, markers);
      kind = marks.includes("-") ? "deleted" : marks.includes("+") ? "added" : "context";
    } else {
      close();
      markers = 0;
      kind = "header";
      if (text.startsWith("diff ")) path = "";
      else if (/^(?:---|\+\+\+) /.test(text)) path = headerPath(text) ?? path;
    }
    if (kind === "context" || kind === "added" || kind === "deleted" || kind === "note") {
      if (first >= 0 && (lines.length - first >= SECTION_LINES || to - lines[first]!.from > SECTION_CHARS)) close();
      if (first < 0) first = lines.length;
    }
    lines.push({ from, to, kind });
    from = to + 1;
  }
  close();
  return { lines, sections };
}
