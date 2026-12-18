import { describe, expect, it } from "vitest";
import { autoFont, type FontSources, fontChoice, fontValue, PREFERRED, resolveFont } from "../src/platform/fontSources";

const sources = (
  device: string[],
  host: { family: string; monospace: boolean }[],
  extra: Partial<FontSources> = {},
): FontSources => ({
  platform: "browser",
  sameMachine: async () => false,
  deviceHas: async (family) => device.includes(family),
  hostFamilies: async () => host,
  hostFaces: async (family) => [`slop-${family}`],
  deviceFallbacks: async () => [],
  ...extra,
});
const auto = fontChoice("", "browser");

describe("font choice", () => {
  it("reads Auto, a device font and a host font", () => {
    expect(fontChoice("", "browser")).toEqual({ source: "auto", family: "" });
    expect(fontChoice(undefined, "tauri")).toEqual({ source: "auto", family: "" });
    expect(fontChoice(fontValue("device", "Iosevka"), "browser")).toEqual({ source: "device", family: "Iosevka" });
    expect(fontChoice("host: Fira Code ", "tauri")).toEqual({ source: "host", family: "Fira Code" });
  });

  it("keeps what a bare name meant before the two lists", () => {
    expect(fontChoice("Iosevka", "browser")).toEqual({ source: "host", family: "Iosevka" });
    expect(fontChoice("Iosevka", "tauri")).toEqual({ source: "device", family: "Iosevka" });
    expect(fontChoice("host:", "tauri")).toEqual({ source: "device", family: "host:" });
  });
});

describe("Auto", () => {
  const [first, second] = PREFERRED.terminal;

  it("takes the first preferred font on this device", async () => {
    expect(await resolveFont("terminal", auto, sources([second!, first!], []))).toEqual([first]);
  });

  it("else the first preferred font the host has, delivered by the daemon", async () => {
    const host = [
      { family: "Inter", monospace: false },
      { family: second!, monospace: true },
    ];
    expect(await resolveFont("terminal", auto, sources([], host))).toEqual([`slop-${second}`, second]);
    expect(await resolveFont("ui", auto, sources([], host))).toEqual(["slop-Inter", "Inter"]);
  });

  it("skips a host family that is not monospace for the terminal", async () => {
    expect(await resolveFont("terminal", auto, sources([], [{ family: first!, monospace: false }]))).toEqual([]);
  });

  it("else the system default, with the desktop's own coverage", async () => {
    const desktop = sources([], [], { platform: "tauri", deviceFallbacks: async (family) => [`fc(${family})`] });
    expect(await resolveFont("terminal", auto, desktop)).toEqual(["fc()"]);
    expect(await resolveFont("ui", auto, sources([], []))).toEqual([]);
  });

  it("names what it settles on, for the picker's label", async () => {
    const host = [{ family: second!, monospace: true }];
    expect(await autoFont("terminal", sources([first!], host))).toEqual({ source: "device", family: first });
    expect(await autoFont("terminal", sources([], host))).toEqual({ source: "host", family: second });
    expect(await autoFont("terminal", sources([], []))).toEqual({ source: "auto", family: "" });
  });

  it("does not ask the host when it is this machine", async () => {
    const asked: string[] = [];
    const local = sources([], [{ family: first!, monospace: true }], {
      sameMachine: async () => true,
      hostFamilies: async () => {
        asked.push("families");
        return [];
      },
    });
    expect(await resolveFont("terminal", auto, local)).toEqual([]);
    expect(asked).toEqual([]);
  });
});

describe("a chosen font", () => {
  it("comes from its own list", async () => {
    const both = sources([], []);
    expect(await resolveFont("ui", fontChoice("device:Iosevka", "browser"), both)).toEqual(["Iosevka"]);
    expect(await resolveFont("ui", fontChoice("host:Iosevka", "browser"), both)).toEqual(["slop-Iosevka", "Iosevka"]);
  });

  it("from the host is a device font when the host is this machine", async () => {
    const local = sources([], [], { sameMachine: async () => true, deviceFallbacks: async () => ["Noto"] });
    expect(await resolveFont("terminal", fontChoice("host:Iosevka", "tauri"), local)).toEqual(["Iosevka", "Noto"]);
  });
});
