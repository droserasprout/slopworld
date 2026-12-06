import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PreferencesService } from "../src/app/services/preferences";
import { Hub } from "../src/hub/hub";
import {
  ClientPreferencesSchema,
  type ClientPreferencesUpdate,
  ClientPreferencesUpdateSchema,
} from "../src/protocol/gen/slopworld_pb";
import { DaemonHttpError, type HttpMethod, type SocketHandlers, type Transport } from "../src/transport/types";
import { parseTheme } from "../src/ui/themes/themes";
import { Draft } from "../src/views/settings/draft";

const preference = (revision: bigint, shared: object = {}, device: object = {}) =>
  toBinary(
    ClientPreferencesSchema,
    create(ClientPreferencesSchema, {
      revision,
      sharedJson: JSON.stringify(shared),
      deviceJson: JSON.stringify(device),
    }),
  );

class Daemon implements Transport {
  readonly kind = "browser";
  handlers!: SocketHandlers;
  readPreferences = async () => preference(0n);
  savePreferences = vi.fn(async (_update: ClientPreferencesUpdate): Promise<Uint8Array> => preference(1n));

  async connect(handlers: SocketHandlers) {
    this.handlers = handlers;
    return { send() {}, close() {} };
  }

  async http(method: HttpMethod, path: string, body?: Uint8Array): Promise<Uint8Array> {
    if (path === "/api/client/preferences/desktop") {
      return method === "GET"
        ? this.readPreferences()
        : this.savePreferences(fromBinary(ClientPreferencesUpdateSchema, body!));
    }
    return new Uint8Array();
  }
}

const wait = (ms = 0) => vi.advanceTimersByTimeAsync(ms);

describe("daemon preferences", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  function setup(daemon: Daemon) {
    const hub = new Hub(daemon);
    const preferences = new PreferencesService(hub, "desktop");
    hub.start();
    return { hub, preferences };
  }

  it("rebases a preference edit after a concurrent change on another device", async () => {
    const daemon = new Daemon();
    daemon.readPreferences = async () => preference(1n, { uiTheme: "nord" });
    const { preferences } = setup(daemon);
    await wait();
    daemon.savePreferences
      .mockImplementationOnce(async () => {
        daemon.readPreferences = async () => preference(2n, { uiTheme: "dracula" });
        throw new DaemonHttpError(409, new Uint8Array(), "conflict");
      })
      .mockImplementationOnce(async () => preference(3n, { uiTheme: "dracula", colorMode: "light" }));
    preferences.set("shared", "colorMode", "light");
    await wait(450);
    expect(daemon.savePreferences).toHaveBeenCalledTimes(2);
    expect(daemon.savePreferences.mock.calls[1]?.[0]).toMatchObject({
      expectedRevision: 2n,
      sharedJson: '{"uiTheme":"dracula","colorMode":"light"}',
    });
    expect(preferences.layers.get().shared).toEqual({ uiTheme: "dracula", colorMode: "light" });
  });
  it("removes an override and rebases the deletion across a server conflict", async () => {
    const daemon = new Daemon();
    daemon.readPreferences = async () => preference(1n, {}, { uiFont: "Example Mono", sidebarWidth: 300 });
    const { preferences } = setup(daemon);
    await wait();
    daemon.savePreferences
      .mockImplementationOnce(async () => {
        daemon.readPreferences = async () => preference(2n, {}, { uiFont: "Updated Mono", sidebarWidth: 340 });
        throw new DaemonHttpError(409, new Uint8Array(), "conflict");
      })
      .mockImplementationOnce(async () => preference(3n, {}, { sidebarWidth: 340 }));
    preferences.reset("device", "uiFont");
    expect(preferences.layers.get().device).toEqual({ sidebarWidth: 300 });
    await wait(450);
    expect(daemon.savePreferences.mock.calls[1]?.[0].deviceJson).toBe('{"sidebarWidth":340}');
    expect(preferences.layers.get().device).toEqual({ sidebarWidth: 340 });
  });

  it("drops a layer the daemon refuses and still saves the other and later edits", async () => {
    const daemon = new Daemon();
    daemon.readPreferences = async () => preference(1n, { uiTheme: "nord" });
    const { preferences } = setup(daemon);
    await wait();
    let revision = 1n;
    daemon.savePreferences.mockImplementation(async (update) => {
      if (update.deviceJson !== undefined) throw new DaemonHttpError(400, new Uint8Array(), "Invalid");
      revision++;
      return preference(revision, JSON.parse(update.sharedJson!));
    });
    preferences.set("device", "sidebarWidth", 320);
    preferences.set("shared", "colorMode", "light");
    await wait(450);
    const sent = daemon.savePreferences.mock.calls.map(([update]) => update);
    const shared = sent.find((update) => update.sharedJson !== undefined);
    expect(shared).toMatchObject({ expectedRevision: 1n, sharedJson: '{"uiTheme":"nord","colorMode":"light"}' });
    expect(shared?.deviceJson).toBeUndefined();
    // The refused device edit goes back and is named, not resent forever.
    expect(preferences.layers.get().device).toEqual({});
    expect(preferences.error.get()).toContain("this device's preferences");
    const calls = daemon.savePreferences.mock.calls.length;
    await wait(1000);
    expect(daemon.savePreferences.mock.calls.length).toBe(calls);

    preferences.set("shared", "uiTheme", "dracula");
    await wait(450);
    expect(daemon.savePreferences.mock.calls.at(-1)?.[0]).toMatchObject({
      expectedRevision: 2n,
      sharedJson: '{"uiTheme":"dracula","colorMode":"light"}',
    });
    expect(preferences.error.get()).toBeNull();
  });
});

it("preserves edits and identifies conflicts when daemon drafts are reloaded", () => {
  const draft = new Draft();
  draft.load({ shell: "sh", pager: "less" });
  draft.edit("pager", "more");
  draft.load({ shell: "bash", pager: "bat" });
  expect(draft.values.get()).toEqual({ shell: "bash", pager: "more" });
  expect(draft.conflicts.get()).toEqual(["pager"]);
  const sent = draft.changes();
  draft.edit("pager", "bat");
  draft.acknowledge(sent);
  expect(draft.changes()).toEqual({ pager: "bat" });
  draft.discard();
  expect(draft.values.get().pager).toBe("more");
});

it("loads legacy UI palettes with hex colors and rejects invalid theme IDs", () => {
  const text = [
    "version = 1",
    'id = "example"',
    'label = "Example #1" # comment',
    'accent = "#112233"',
    'viewBg = "#223344"',
    'lead = "#ffffff"',
  ].join("\n");
  expect(parseTheme(text)).toMatchObject({ id: "example", label: "Example #1", ui: { "--bg": "#223344" } });
  expect(() => parseTheme(text.replace("example", "../example"))).toThrow("stable ID");
});
