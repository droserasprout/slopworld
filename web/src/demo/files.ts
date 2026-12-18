//! A checkout's files for the landing-page demo: listings, working text, the index, what
//! HEAD holds, and the diffs between them. `World` keeps one per checkout.

import { cannedBase, cannedPatch, cannedText } from "./content";

/** A directory's entries, by name. */
export interface Listing {
  dirs?: string[];
  files?: string[];
}
/** A changed file as `git status --porcelain` codes it, with line counts from HEAD. */
export interface GitFile {
  path: string;
  status: string;
  added: bigint;
  deleted: bigint;
}
/** Files by path relative to the checkout root, byte for byte. */
export type Files = Record<string, string>;
export interface Checkout {
  /** Directory listings by path relative to the checkout root; "" is the root. */
  tree: Record<string, Listing>;
  /** Each file's working text. */
  text: Files;
  /** What the index holds: the next commit. */
  index: Files;
  /** What HEAD holds. */
  base: Files;
  /** Each saved file's version, so a reader reloads it after a save. */
  stamps: Record<string, number>;
}

const TREE: Record<string, Listing> = {
  "": {
    dirs: ["docs", "notes", "slopd", "web"],
    files: [".gitignore", "AGENTS.md", "Cargo.toml", "README.md", "justfile"],
  },
  slopd: { dirs: ["src"], files: ["Cargo.toml"] },
  "slopd/src": { dirs: ["sandbox", "sessions"], files: ["main.rs"] },
  "slopd/src/sandbox": { files: ["mod.rs", "plan.rs", "presets.rs", "presets_tests.rs"] },
  "slopd/src/sessions": { files: ["mod.rs", "tmux.rs"] },
  docs: { files: ["book.toml"] },
  notes: { files: ["README.md", "sandbox-isolation.md"] },
  web: { files: ["package.json", "vite.config.ts"] },
};
/** Files the main checkout holds but has not committed. */
const UNTRACKED = ["slopd/src/sandbox/presets_tests.rs"];
/** Files whose canned change is staged. */
const STAGED = ["slopd/src/sandbox/presets.rs"];

export const parent = (path: string) => path.slice(0, Math.max(path.lastIndexOf("/"), 0));
export const join = (dir: string, name: string) => (dir ? `${dir}/${name}` : name);
export const leaf = (path: string) => path.slice(path.lastIndexOf("/") + 1);
/** Whether a path or one of its directories starts with a dot. */
export const hiddenPath = (path: string) => path.split("/").some((part) => part.startsWith("."));

const listFiles = (tree: Record<string, Listing>) =>
  Object.entries(tree).flatMap(([dir, { files = [] }]) => files.map((file) => join(dir, file)));
const sorted = (names: Iterable<string>) => [...new Set(names)].sort();

/** What HEAD holds as the page opens. */
export function cannedHead(): Files {
  return Object.fromEntries(
    listFiles(TREE)
      .filter((path) => !UNTRACKED.includes(path))
      .map((path) => [path, cannedBase(path)]),
  );
}

/** The main checkout as the page opens on it: one staged change, one unstaged, one untracked file. */
export function cannedCheckout(): Checkout {
  const tree = structuredClone(TREE);
  const base = cannedHead();
  const text = Object.fromEntries(listFiles(tree).map((path) => [path, cannedText(path)]));
  const index = { ...base };
  for (const path of STAGED) index[path] = text[path]!;
  return { tree, text, index, base, stamps: {} };
}

/** A clean checkout of `head`, as a new worktree starts. */
export function checkoutOf(head: Files): Checkout {
  const checkout: Checkout = { tree: { "": {} }, text: { ...head }, index: { ...head }, base: { ...head }, stamps: {} };
  for (const path of Object.keys(head)) addEntry(checkout, path, "file");
  return checkout;
}

export const isFile = (checkout: Checkout, path: string) => !!checkout.tree[parent(path)]?.files?.includes(leaf(path));
export const isDir = (checkout: Checkout, path: string) => path in checkout.tree;
export const allFiles = (checkout: Checkout) => listFiles(checkout.tree);
/** A file's working text; undefined when there is no such file. */
export const working = (checkout: Checkout, path: string) =>
  isFile(checkout, path) ? (checkout.text[path] ?? "") : undefined;

/** Add a file or directory, and the directories above it. */
export function addEntry(checkout: Checkout, path: string, kind: "file" | "dir"): void {
  const { tree } = checkout;
  const dir = parent(path);
  if (path && dir !== path && !isDir(checkout, dir)) addEntry(checkout, dir, "dir");
  tree[dir] ??= {};
  const home = tree[dir]!;
  if (kind === "file") {
    home.files = sorted([...(home.files ?? []), leaf(path)]);
    checkout.text[path] ??= "";
  } else {
    home.dirs = sorted([...(home.dirs ?? []), leaf(path)]);
    tree[path] ??= {};
  }
}

/** Set or remove one working file. */
export function writeFile(checkout: Checkout, path: string, text: string | undefined): void {
  if (text === undefined) {
    if (isFile(checkout, path)) move(checkout, path, undefined);
    return;
  }
  if (!isFile(checkout, path)) addEntry(checkout, path, "file");
  if (checkout.text[path] !== text) checkout.stamps[path] = (checkout.stamps[path] ?? 1) + 1;
  checkout.text[path] = text;
}

/** Rename `from` to `to`, or remove it when `to` is undefined, with everything under it.
 * Returns each file it moved: its old path and its new one. */
export function move(checkout: Checkout, from: string, to: string | undefined): [string, string | undefined][] {
  const { tree } = checkout;
  const home = tree[parent(from)];
  if (!home) return [];
  const name = leaf(from);
  const wasFile = !!home.files?.includes(name);
  const files = wasFile ? [from] : allFiles(checkout).filter((each) => each.startsWith(`${from}/`));
  home.files = home.files?.filter((each) => each !== name);
  home.dirs = home.dirs?.filter((each) => each !== name);
  const renamed = (path: string) => (to === undefined ? undefined : to + path.slice(from.length));
  if (!wasFile)
    for (const dir of Object.keys(tree).filter((each) => each === from || each.startsWith(`${from}/`))) {
      const next = renamed(dir);
      if (next !== undefined) tree[next] = tree[dir]!;
      delete tree[dir];
    }
  if (to !== undefined) addEntry(checkout, to, wasFile ? "file" : "dir");
  return files.map((path) => {
    const next = renamed(path);
    const text = checkout.text[path] ?? "";
    delete checkout.text[path];
    delete checkout.stamps[path];
    if (next !== undefined) checkout.text[next] = text;
    return [path, next];
  });
}

/** One file's porcelain status: HEAD against the index, then the index against the working file. */
function gitEntry(checkout: Checkout, path: string): GitFile | undefined {
  const head = checkout.base[path];
  const staged = checkout.index[path];
  const work = working(checkout, path);
  if (head === undefined && staged === undefined) {
    return work === undefined ? undefined : { path, status: "??", ...counts(undefined, work) };
  }
  // A file deleted in the index and present again on disk is untracked until staged.
  if (staged === undefined && work !== undefined) return { path, status: "??", ...counts(head, work) };
  const x = head === staged ? " " : head === undefined ? "A" : staged === undefined ? "D" : "M";
  const y = staged === work ? " " : work === undefined ? "D" : "M";
  if (x === " " && y === " ") return undefined;
  return { path, status: x + y, ...counts(head, work) };
}

/** Every changed file of a checkout, by path. */
export function gitStatus(checkout: Checkout): GitFile[] {
  const paths = sorted([...Object.keys(checkout.base), ...Object.keys(checkout.index), ...allFiles(checkout)]);
  return paths.flatMap((path) => {
    const entry = gitEntry(checkout, path);
    return entry ? [entry] : [];
  });
}

/** `git diff` of one file from `before` to `after`; undefined text is an absent file. The
 * canned changes keep their canned hunks. */
export function patch(path: string, before: string | undefined, after: string | undefined): string {
  if (before === after) return "";
  if (before === cannedBase(path) && after === cannedText(path)) {
    const canned = cannedPatch(path);
    if (canned) return canned;
  }
  return diff(path, before, after);
}

/** A matcher for the checkout's `.gitignore`: anchored, directory-only and name patterns. */
export function ignorer(checkout: Checkout): (path: string, dir: boolean) => boolean {
  const rules = (working(checkout, ".gitignore") ?? "")
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line && !line.startsWith("#"))
    .map((line) => {
      const dirOnly = line.endsWith("/");
      const body = line.replace(/\/$/, "");
      const anchored = body.includes("/");
      const source = body
        .replace(/^\//, "")
        .replace(/[.+^${}()|[\]\\]/g, "\\$&")
        .replace(/\*/g, "[^/]*")
        .replace(/\?/g, "[^/]");
      return { dirOnly, anchored, pattern: new RegExp(`^${source}$`) };
    });
  return (path, dir) => {
    const parts = path.split("/");
    return parts.some((part, i) => {
      const isDir = dir || i < parts.length - 1;
      const prefix = parts.slice(0, i + 1).join("/");
      return rules.some(
        (rule) => (!rule.dirOnly || isDir) && (rule.anchored ? rule.pattern.test(prefix) : rule.pattern.test(part)),
      );
    });
  };
}

/** Lines of a text; a last line without its newline carries NO_EOL, so the newline counts as a change. */
const NO_EOL = "\u0000";
const lines = (text: string) => {
  if (!text) return [];
  const all = text.split("\n");
  if (all.at(-1) === "") all.pop();
  else all[all.length - 1] += NO_EOL;
  return all;
};

type Op = [kind: " " | "-" | "+", line: string];

/** Past this many line pairs a diff replaces the whole file rather than search for the shortest edit. */
const DIFF_LIMIT = 4_000_000;

/** The shortest line edit from `a` to `b`, by longest common subsequence. */
function edits(a: string[], b: string[]): Op[] {
  if (a.length * b.length > DIFF_LIMIT)
    return [...a.map((line): Op => ["-", line]), ...b.map((line): Op => ["+", line])];
  const table = Array.from({ length: a.length + 1 }, () => new Uint32Array(b.length + 1));
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--)
      table[i]![j] = a[i] === b[j] ? table[i + 1]![j + 1]! + 1 : Math.max(table[i + 1]![j]!, table[i]![j + 1]!);
  const ops: Op[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      ops.push([" ", a[i++]!]);
      j++;
    } else if (j < b.length && (i === a.length || table[i]![j + 1]! >= table[i + 1]![j]!)) ops.push(["+", b[j++]!]);
    else ops.push(["-", a[i++]!]);
  }
  return ops;
}

/** Lines added and removed from `before` to `after`. */
export function counts(before: string | undefined, after: string | undefined): { added: bigint; deleted: bigint } {
  const ops = edits(lines(before ?? ""), lines(after ?? ""));
  return {
    added: BigInt(ops.filter(([kind]) => kind === "+").length),
    deleted: BigInt(ops.filter(([kind]) => kind === "-").length),
  };
}

const CONTEXT = 3;

/** A unified diff of `path` from `before` to `after`; undefined text is an absent file. */
function diff(path: string, before: string | undefined, after: string | undefined): string {
  const head = [`diff --git a/${path} b/${path}`];
  if (before === undefined) head.push("new file mode 100644", "--- /dev/null", `+++ b/${path}`);
  else if (after === undefined) head.push("deleted file mode 100644", `--- a/${path}`, "+++ /dev/null");
  else head.push("index 6d3f7b2..0000000 100644", `--- a/${path}`, `+++ b/${path}`);
  const ops = edits(lines(before ?? ""), lines(after ?? ""));
  const changed = ops.flatMap(([kind], at) => (kind === " " ? [] : [at]));
  const hunks: string[] = [];
  for (let k = 0; k < changed.length; ) {
    const start = Math.max(changed[k]! - CONTEXT, 0);
    let end = changed[k]!;
    while (k < changed.length && changed[k]! - end <= 2 * CONTEXT) end = changed[k++]!;
    end = Math.min(end + CONTEXT, ops.length - 1);
    const earlier = ops.slice(0, start);
    const span = ops.slice(start, end + 1);
    const at = (side: "-" | "+", among: Op[]) => among.filter(([kind]) => kind !== (side === "-" ? "+" : "-")).length;
    const oldCount = at("-", span);
    const newCount = at("+", span);
    const oldStart = oldCount ? at("-", earlier) + 1 : at("-", earlier);
    const newStart = newCount ? at("+", earlier) + 1 : at("+", earlier);
    hunks.push(`@@ -${oldStart},${oldCount} +${newStart},${newCount} @@`);
    for (const [kind, line] of span) {
      if (line.endsWith(NO_EOL)) hunks.push(kind + line.slice(0, -1), "\\ No newline at end of file");
      else hunks.push(kind + line);
    }
  }
  return [...head, ...hunks, ""].join("\n");
}
