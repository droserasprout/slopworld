import { describe, expect, it } from "vitest";
import { settingsPages } from "../src/views/settings/pages";
import { type SearchablePage, searchIndex, searchSettings } from "../src/views/settings/search";

const pages: SearchablePage[] = [
  { id: "group", label: "Appearance" },
  {
    id: "interface",
    label: "Interface",
    parent: "group",
    component: true,
    search: [
      { label: "Color", keywords: ["theme"] },
      { label: "Color mode", group: "Color", keywords: ["dark"] },
      { label: "UI scale", group: "Display", keywords: ["zoom"] },
    ],
  },
  {
    id: "general",
    label: "General",
    component: true,
    search: [{ label: "Time zone", group: "Locale" }, { label: "Locale" }],
  },
];

const labels = (query: string) => searchSettings(pages, query).map((result) => result.label);

describe("settings search", () => {
  it("lists pages and their entries with paths, skipping pages without a component", () => {
    expect(searchIndex(pages).map(({ label, path, target }) => [label, path, target])).toEqual([
      ["Interface", "Appearance", undefined],
      ["Color", "Appearance › Interface", "Color"],
      ["Color mode", "Appearance › Interface › Color", "Color mode"],
      ["UI scale", "Appearance › Interface › Display", "UI scale"],
      ["General", "Settings", undefined],
      ["Time zone", "General › Locale", "Time zone"],
      ["Locale", "General", "Locale"],
    ]);
  });

  it("ranks label prefixes over word matches over paths and keywords", () => {
    expect(labels("zone")).toEqual(["Time zone"]);
    expect(labels("col")).toEqual(["Color", "Color mode"]);
    expect(labels("locale")).toEqual(["Locale", "Time zone"]);
    expect(labels("zoom")).toEqual(["UI scale"]);
    expect(labels("appearance")).toEqual(["Interface", "Color", "Color mode", "UI scale"]);
  });

  it("needs every word to match, ignoring case and accents", () => {
    expect(labels("DARK interface")).toEqual(["Color mode"]);
    expect(labels("dark general")).toEqual([]);
    expect(labels("tíme")).toEqual(["Time zone"]);
    expect(labels("   ")).toEqual([]);
  });

  it("finds a setting on the real pages", () => {
    const [first] = searchSettings(settingsPages, "time zone");
    expect(first).toMatchObject({ page: "general", label: "Time zone", path: "General › Locale" });
  });

  it("names each entry once per page, so a jump has one row to land on", () => {
    for (const page of settingsPages) {
      const keys = (page.search ?? []).map((entry) => `${entry.group ?? ""}/${entry.label}`);
      expect(new Set(keys).size, page.id).toBe(keys.length);
    }
  });
});
