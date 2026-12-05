//! Name suggestion for copied agents, projects, and templates.

export function copyName(source: string, taken: Iterable<string>, fallback: string): string {
  const stem = source.replace(/[ _-]\d+$/, "").replace(/[ _-]+$/, "") || source || fallback;
  const used = new Set(taken);
  let suffix = 2;
  while (used.has(`${stem}-${suffix}`)) suffix++;
  return `${stem}-${suffix}`;
}
