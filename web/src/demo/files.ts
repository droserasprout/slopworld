//! A checkout's files for the landing-page demo: listings, working text, what the last
//! commit holds, and the diffs between them. `World` keeps one per checkout.

import { cannedBase, cannedPatch, cannedText } from "./content";

/** A directory's entries, by name. */
export interface Listing {
  dirs?: string[];
  files?: string[];
}
/** A changed file as `git status --porcelain` codes it, with line counts. */
export interface GitFile {
  path: string;
  status: string;
  added: bigint;
  deleted: bigint;
}
export interface Checkout {
  /** Directory listings by path relative to the checkout root; "" is the root. */
  tree: Record<string, Listing>;
  /** Each file's text, byte for byte. */
  text: Record<string, string>;
  /** Each file's text at the last commit; a file without one is untracked. */
  base: Record<string, string>;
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

export const parent = (path: string) => path.slice(0, Math.max(path.lastIndexOf("/"), 0));
export const join = (dir: string, name: string) => (dir ? `${dir}/${name}` : name);
export const leaf = (path: string) => path.slice(path.lastIndexOf("/") + 1);
/** Whether a path or one of its directories starts with a dot. */
export const hiddenPath = (path: string) => path.split("/").some((part) => part.startsWith("."));

const listFiles = (tree: Record<string, Listing>) =>
  Object.entries(tree).flatMap(([dir, { files = [] }]) => files.map((file) => join(dir, file)));
const sorted = (names: Iterable<string>) => [...new Set(names)].sort();

/** The main checkout as the page opens on it. */
export function cannedCheckout(): Checkout {
  const tree = structuredClone(TREE);
  const files = listFiles(tree);
  return {
    tree,
    text: Object.fromEntries(files.map((path) => [path, cannedText(path)])),
    base: Object.fromEntries(files.filter((path) => !UNTRACKED.includes(path)).map((path) => [path, cannedBase(path)])),
    stamps: {},
  };
}

/** A new checkout of what `from` has committed, as a new worktree starts. */
export function committedCheckout(from: Checkout): Checkout {
  const checkout: Checkout = { tree: { "": {} }, text: { ...from.base }, base: { ...from.base }, stamps: {} };
  for (const path of Object.keys(from.base)) addEntry(checkout, path, "file");
  return checkout;
}

export const isFile = (checkout: Checkout, path: string) => !!checkout.tree[parent(path)]?.files?.includes(leaf(path));
export const isDir = (checkout: Checkout, path: string) => path in checkout.tree;
export const allFiles = (checkout: Checkout) => listFiles(checkout.tree);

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

/** A file's status against the last commit, given its entry before the change; undefined when clean. */
export function gitEntry(checkout: Checkout, path: string, prior?: GitFile): GitFile | undefined {
  const text = isFile(checkout, path) ? (checkout.text[path] ?? "") : undefined;
  const before = checkout.base[path];
  const index = prior && prior.status[0] !== " " && prior.status[0] !== "?" ? prior.status[0]! : "";
  if (text === undefined) {
    if (before === undefined) return undefined;
    return { path, status: index === "D" ? "D " : `${index || " "}D`, added: 0n, deleted: count(before) };
  }
  if (before === undefined) return { path, status: index ? `${index}M` : "??", added: count(text), deleted: 0n };
  if (text === before) return index ? { ...prior!, status: `${index} ` } : undefined;
  const { added, deleted } = counts(before, text);
  return { path, status: `${index || " "}M`, added, deleted };
}

/** `git diff` of one file in `checkout`. The canned changes keep their canned patch until edited. */
export function patch(checkout: Checkout, path: string, canned: boolean): string {
  const text = isFile(checkout, path) ? (checkout.text[path] ?? "") : undefined;
  const fixed = canned && text === cannedText(path) ? cannedPatch(path) : undefined;
  return fixed ?? diff(path, checkout.base[path], text);
}

const lines = (text: string) => {
  const all = text.split("\n");
  if (all.at(-1) === "") all.pop();
  return all;
};
const count = (text: string) => BigInt(lines(text).length);

type Op = [kind: " " | "-" | "+", line: string];

/** The shortest line edit from `a` to `b`, by longest common subsequence. */
function edits(a: string[], b: string[]): Op[] {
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

function counts(before: string, after: string): { added: bigint; deleted: bigint } {
  const ops = edits(lines(before), lines(after));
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
    hunks.push(`@@ -${oldStart},${oldCount} +${newStart},${newCount} @@`, ...span.map(([kind, line]) => kind + line));
  }
  return [...head, ...hunks, ""].join("\n");
}
