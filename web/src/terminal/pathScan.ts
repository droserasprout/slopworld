//! File paths printed in terminal rows, ported from the mod's `PathScan`.
//!
//! Scanned on Ctrl+press only, never while painting. A hit is only a candidate:
//! the path menu resolves it against the session's working directory and asks the
//! daemon whether it exists before offering anything.

export interface PathHit {
  readonly path: string;
  /** Source line from a `:line` or `:line:column` suffix; 0 when there is none. */
  readonly line: number;
}

const boundary = (c: string) => /\s/u.test(c) || c === '"' || c === "`" || c === "<" || c === ">" || c === "|" || c === "=";
const wrapper = (c: string) => c === "(" || c === "[" || c === "{" || c === "'";
const tail = (c: string) => ")]}',;:!?.".includes(c);
const digits = (text: string) => /^\d+$/.test(text);

/** The path around string index `column` of a row's text, if it looks like one. */
export function pathAt(text: string, column: number): PathHit | undefined {
  if (!text || column < 0 || column >= text.length) return;
  let start = column;
  let end = column + 1;
  while (start > 0 && !boundary(text[start - 1]!)) start--;
  while (end < text.length && !boundary(text[end]!)) end++;
  while (start < end && wrapper(text[start]!)) start++;
  while (end > start && tail(text[end - 1]!)) end--;

  // Strip numeric suffixes right to left: the leftmost number is the line.
  let line = 0;
  let location = end;
  while (location > start) {
    const colon = text.lastIndexOf(":", location - 1);
    if (colon < start || !digits(text.slice(colon + 1, location))) break;
    const value = Number(text.slice(colon + 1, location));
    line = Number.isSafeInteger(value) && value <= 2 ** 31 - 1 ? value : 0;
    location = colon;
  }
  end = location;
  if (end <= start) return;

  const path = text.slice(start, end);
  // A scheme's `//` is not a directory separator; URLs belong to the URL scan.
  if (path.includes("://")) return;
  if (path[0] === "/") return path.length < 2 ? undefined : { path, line };
  if (!path.startsWith("./") && !path.startsWith("../") && !path.includes("/") && !looksLikeRootFile(path)) return;
  return { path, line };
}

function looksLikeRootFile(path: string): boolean {
  const dot = path.lastIndexOf(".");
  return dot >= 0 && dot + 1 < path.length;
}

/**
 * A dash right after an extension may start prose ("file.rs—the next"). Only a
 * candidate: the caller checks the complete name first and this one exists.
 */
export function beforeProseDash(name: string): string | undefined {
  for (let i = 0; i < name.length; i++) {
    if (name[i] !== "—" && name[i] !== "–") continue;
    const dot = name.lastIndexOf(".", i);
    if (dot <= 0 || dot === i - 1) continue;
    if (/^[A-Za-z0-9]+$/.test(name.slice(dot + 1, i))) return name.slice(0, i);
  }
}

/** Collapse `.` and `..` in an absolute path; undefined when it climbs above `/`. */
function normalize(path: string): string | undefined {
  const parts: string[] = [];
  for (const part of path.split("/")) {
    if (!part || part === ".") continue;
    if (part === "..") {
      if (!parts.length) return;
      parts.pop();
    } else parts.push(part);
  }
  return "/" + parts.join("/");
}

/**
 * Resolve a printed path against the terminal's working directory and require the
 * result to stay lexically below `root` (`PathScan.ResolveProjectPath`). Symlinks are
 * not followed; the daemon's read boundaries own physical containment.
 */
export function resolveProjectPath(root: string, cwd: string | undefined, path: string): string | undefined {
  if (!root.startsWith("/") || !path) return;
  const rootPath = normalize(root);
  if (!rootPath) return;
  const base = cwd?.startsWith("/") ? cwd : rootPath;
  const absolute = normalize(path.startsWith("/") ? path : `${base}/${path}`);
  if (!absolute) return;
  const prefix = rootPath === "/" ? "/" : rootPath + "/";
  if (absolute === rootPath || !absolute.startsWith(prefix)) return;
  return absolute;
}
