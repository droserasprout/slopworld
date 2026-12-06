import { expect, it } from "vitest";
import { fontGroups } from "../src/views/settings/fontGroups";

it("groups fonts by the leading family word and preserves sorted installed names", () => {
  expect(fontGroups(["Noto Sans Mono", "courier", "noto Serif", "Noto Sans Mono", "", "Courier"])).toEqual([
    { label: "courier", faces: ["courier"] },
    { label: "Noto", faces: ["Noto Sans Mono", "noto Serif"] },
  ]);
});

it("groups compacted and renamed Nerd Font faces under the installed original", () => {
  expect(
    fontGroups([
      "NotoSansM Nerd Font Mono",
      "CaskaydiaCove Nerd Font",
      "Cascadia Code",
      "Noto Sans Mono",
      "Hack Nerd Font Propo",
      "Hack Nerd Font Mono",
    ]),
  ).toEqual([
    { label: "Cascadia", faces: ["Cascadia Code", "CaskaydiaCove Nerd Font"] },
    { label: "Hack", faces: ["Hack Nerd Font Mono", "Hack Nerd Font Propo"] },
    { label: "Noto", faces: ["Noto Sans Mono", "NotoSansM Nerd Font Mono"] },
  ]);
});
