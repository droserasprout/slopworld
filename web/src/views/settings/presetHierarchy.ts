//! Order one source group of sandbox presets by its resolvable dependencies.

interface Entry {
  name?: string;
  requires: readonly string[];
}

export function presetHierarchy<T extends Entry>(entries: readonly T[]): { entry: T; depth: number }[] {
  const sorted = [...entries].sort(
    (a, b) =>
      Number(b.name === "global") - Number(a.name === "global") ||
      (a.name ?? "").localeCompare(b.name ?? "", undefined, { sensitivity: "base" }),
  );
  const byName = new Map(sorted.map((entry) => [entry.name, entry]));
  const directParent = (entry: T): T | undefined => {
    if (entry.name === "global") return undefined;
    // global's own parts (the hide-* lists) sit under it, not among the optional presets.
    if (entry.name && byName.get("global")?.requires.includes(entry.name)) return byName.get("global");
    if (entry.requires.length === 1) return byName.get(entry.requires[0]);
    if (entry.name === "slopworld-debug" && entry.requires.includes("slopworld-dev"))
      return byName.get("slopworld-dev");
  };
  const children = new Map<T | undefined, T[]>();
  for (const entry of sorted) {
    let parent = directParent(entry);
    const seen = new Set([entry]);
    for (let ancestor = parent; ancestor; ancestor = directParent(ancestor)) {
      if (seen.has(ancestor)) {
        parent = undefined;
        break;
      }
      seen.add(ancestor);
    }
    const group = children.get(parent) ?? [];
    group.push(entry);
    children.set(parent, group);
  }
  const result: { entry: T; depth: number }[] = [];
  const append = (parent: T | undefined, depth: number) => {
    for (const entry of children.get(parent) ?? []) {
      result.push({ entry, depth });
      append(entry, depth + 1);
    }
  };
  append(undefined, 0);
  return result;
}
