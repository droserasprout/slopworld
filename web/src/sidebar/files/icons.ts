//! File icon lookup from the vendored catalog's filename and extension tables.

import manifest from "../../../../assets/fileicons/manifest.toml?raw";

const images = import.meta.glob<string>("../../../../assets/fileicons/svg/*.svg", {
  eager: true,
  query: "?raw",
  import: "default",
});
const urls = new Map(
  Object.entries(images).map(([path, svg]) => [path, `data:image/svg+xml,${encodeURIComponent(svg)}`]),
);
const names = new Map<string, string>();
const extensions = new Map<string, string>();
let icon = "";
for (const line of manifest.split("\n")) {
  const table = /^\[([\w-]+)\]/.exec(line);
  if (table) icon = table[1]!;
  const mapping = /^(names|ext)\s*=\s*\[(.*)\]/.exec(line);
  if (!mapping || !icon) continue;
  const entries = mapping[1] === "names" ? names : extensions;
  for (const value of mapping[2]!.matchAll(/"([^"]+)"/g)) entries.set(value[1]!.toLowerCase(), icon);
}

export function fileIcon(name: string, directory: boolean): string | undefined {
  const lower = name.toLowerCase();
  let icon = directory ? "folder-base" : names.get(lower);
  // From the first dot after the first character, as `FileIcons.Pick`: a leading dot makes
  // a file hidden, it does not start its extension. Dotfiles use the name table.
  for (let dot = lower.indexOf(".", 1); !icon && dot > 0; dot = lower.indexOf(".", dot + 1)) {
    icon = extensions.get(lower.slice(dot + 1));
  }
  return urls.get(`../../../../assets/fileicons/svg/${icon ?? "document"}.svg`);
}
