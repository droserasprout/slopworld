import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AppContext } from "../src/app/context";
import { Value } from "../src/hub/value";

const ui = vi.hoisted(() => ({ fail: vi.fn(), viewFile: vi.fn(), editInEditor: vi.fn(), focusInFiles: vi.fn() }));
vi.mock("../src/views/agents/sessionUi", () => ({ showActionError: ui.fail }));
vi.mock("../src/views/files/FileMenu", () => ({ ...ui, openInItems: () => [], fileActionItems: () => [] }));

import { closeOverlay, type MenuItem, overlays } from "../src/ui/kit/overlay";
import { openPathMenu } from "../src/views/terminal/pathMenu";
import { fakeHub } from "./fake-hub";

const scope = { key: "k", project: "repo", worktree: "main", root: "/repo" };

function setup(replies: Parameters<typeof fakeHub>[0] = {}) {
  const fake = fakeHub({
    "GET sessionCwd": () => ({ path: "/repo/src" }),
    "GET browse": () => ({ dirs: ["dir"], files: ["a.rs", "data.bin", "pic.png"], truncated: false }),
    ...replies,
  });
  fake.state.sessions.set([{ name: "agent", project: "repo", worktree: "" }, { name: "loose" }]);
  const app = {
    hub: fake.hub,
    services: { projects: { scopes: new Value([scope]) } },
  } as unknown as AppContext;
  const open = (path: string, session = "agent") => openPathMenu(app, { session, path, line: 7 }, 1, 2);
  return { ...fake, app, open };
}

function menu(): readonly MenuItem[] | undefined {
  const overlay = overlays.get().find(({ kind }) => kind === "menu");
  if (overlay?.kind !== "menu") return;
  return typeof overlay.items === "function" ? overlay.items() : overlay.items;
}
const labels = () => menu()?.map(({ label }) => label);

beforeEach(() => {
  vi.resetAllMocks();
  for (const { id } of overlays.get()) closeOverlay(id);
});

describe("terminal path menu", () => {
  it("resolves against the terminal's directory and carries the line", async () => {
    const { app, open, last } = setup();
    await open("a.rs");
    expect(last("GET browse")).toMatchObject({ query: { path: "/repo/src", hidden: true, gitignore: false } });
    expect(labels()).toEqual(["Focus", "View", "Edit", "Copy path"]);
    const target = { scope, path: "src/a.rs" };
    menu()!.find(({ label }) => label === "View")!.run!();
    menu()!.find(({ label }) => label === "Edit")!.run!();
    menu()!.find(({ label }) => label === "Focus")!.run!();
    expect(ui.viewFile).toHaveBeenCalledWith(app, target, 7);
    expect(ui.editInEditor).toHaveBeenCalledWith(app, target, 7);
    expect(ui.focusInFiles).toHaveBeenCalledWith(app, target);
  });

  it.each([
    ["pic.png", ["Focus", "View", "Copy path"]],
    ["data.bin", ["Focus", "Copy path"]],
    ["dir/", ["Focus", "Copy path"]],
  ])("offers what %s supports", async (path, expected) => {
    await setup().open(path);
    expect(labels()).toEqual(expected);
  });

  it("drops prose after a dash only when the shorter name exists", async () => {
    const { open } = setup();
    await open("a.rs—the");
    expect(labels()).toContain("Edit");
    closeOverlay(overlays.get()[0]!.id);
    await open("b.rs—the");
    expect(labels()).toBeUndefined();
  });

  it("offers nothing for missing paths, or paths and sessions outside a checkout", async () => {
    const { open, routes } = setup();
    await open("missing.rs");
    expect(labels()).toBeUndefined();
    const browsed = routes().filter((route) => route === "GET browse").length;
    await open("../../etc/passwd");
    await open("a.rs", "loose");
    await open("a.rs", "gone");
    expect(labels()).toBeUndefined();
    expect(routes().filter((route) => route === "GET browse")).toHaveLength(browsed);
    expect(ui.fail).not.toHaveBeenCalled();
  });

  it("stays silent when the terminal's directory cannot be read", async () => {
    const denied = () => Promise.reject(new Error("gone"));
    await setup({ "GET sessionCwd": denied }).open("a.rs");
    expect([labels(), ui.fail.mock.calls]).toEqual([undefined, []]);
  });

  it("asks for the path itself when a capped listing lacks it", async () => {
    const capped = () => ({ dirs: [], files: [], truncated: true });
    await setup({ "GET browse": capped, "GET fileStat": () => ({ isFile: true }) }).open("far.rs");
    expect(labels()).toContain("Edit");
    closeOverlay(overlays.get()[0]!.id);
    await setup({ "GET browse": capped, "GET fileStat": () => ({ isFile: false }) }).open("far");
    expect(labels()).toEqual(["Focus", "Copy path"]);
  });

  it("reports a failed lookup, unless the connection it ran on is gone", async () => {
    await setup({ "GET browse": () => Promise.reject(new Error("slow")) }).open("a.rs");
    expect(ui.fail).toHaveBeenCalledOnce();
    const fake = setup({
      "GET browse": () => {
        fake.reconnect();
        throw new Error("slow");
      },
    });
    await fake.open("a.rs");
    expect(ui.fail).toHaveBeenCalledOnce();
  });

  it("the latest click wins over a slower earlier one", async () => {
    let release!: () => void;
    const held = new Promise<void>((resolve) => (release = resolve));
    const { open } = setup({
      "GET browse": async ({ query }) => {
        if ((query as { path: string }).path === "/repo/slow") await held;
        return { dirs: [], files: ["a.rs"], truncated: false };
      },
    });
    const slow = open("/repo/slow/a.rs");
    await open("a.rs");
    const shown = overlays.get();
    release();
    await slow;
    expect(overlays.get()).toBe(shown);
    expect(shown).toHaveLength(1);
  });
});
