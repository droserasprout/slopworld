//! Installed font identity and menu grouping, matching the mod's FontFamilyIdentity.

const aliases: Readonly<Record<string, string>> = {
  caskaydiamono: "cascadiamono",
  caskaydiacove: "cascadiacode",
  saucecodepro: "sourcecodepro",
  literationmono: "liberationmono",
  notosansm: "notosansmono",
  dejavusansm: "dejavusansmono",
};
const nerd = (name: string) => name.toLowerCase().indexOf(" nerd font");
const base = (name: string) => nerd(name) < 0 ? name : name.slice(0, nerd(name));
const leading = (name: string) => name.split(" ")[0] || name;
const compare = (left: string, right: string) => {
  const a = left.toLowerCase();
  const b = right.toLowerCase();
  return a < b ? -1 : a > b ? 1 : 0;
};
const key = (name: string) => {
  const normalized = base(name).replace(/[ -]/g, "").toLowerCase();
  return aliases[normalized] ?? normalized;
};

export function fontGroups(names: readonly string[]): { label: string; faces: string[] }[] {
  const installed = new Map<string, string>();
  const originals = new Map<string, string>();
  for (const name of names) {
    if (!name || installed.has(name.toLowerCase())) continue;
    installed.set(name.toLowerCase(), name);
    if (nerd(name) < 0 && !originals.has(key(name))) originals.set(key(name), name);
  }
  const groups = new Map<string, { label: string; faces: string[] }>();
  for (const name of installed.values()) {
    const label = leading(nerd(name) < 0 ? name : originals.get(key(name)) ?? base(name));
    const group = groups.get(label.toLowerCase()) ?? { label, faces: [] };
    group.faces.push(name);
    groups.set(label.toLowerCase(), group);
  }
  return [...groups.values()].sort((a, b) => compare(a.label, b.label)).map(({ label, faces }) => ({
    label, faces: faces.sort(compare),
  }));
}
