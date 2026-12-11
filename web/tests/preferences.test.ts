import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PreferencesService } from "../src/app/services/preferences";
import { Hub } from "../src/hub/hub";
import {
  ClientPreferencesSchema,
  type ClientPreferencesUpdate,
  ClientPreferencesUpdateSchema,
  EventSchema,
} from "../src/protocol/gen/slopworld_pb";
import { DaemonHttpError, type HttpMethod, type SocketHandlers, type Transport } from "../src/transport/types";
import { activeSlot, parseTheme, terminalPalette, uiPalette } from "../src/ui/themes/themes";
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
  endpointIdentity: number | undefined;
  reads = 0;
  readPreferences: () => Promise<Uint8Array> = async () => preference(0n);
  savePreferences = vi.fn(async (_update: ClientPreferencesUpdate): Promise<Uint8Array> => preference(1n));

  async connect(handlers: SocketHandlers) {
    this.handlers = handlers;
    return { endpointIdentity: this.endpointIdentity, send() {}, close() {} };
  }

  async http(method: HttpMethod, path: string, body?: Uint8Array): Promise<Uint8Array> {
    if (path === "/api/client/preferences/desktop") {
      if (method === "GET") this.reads++;
      return method === "GET"
        ? this.readPreferences()
        : this.savePreferences(fromBinary(ClientPreferencesUpdateSchema, body!));
    }
    return new Uint8Array();
  }

  pushRevision(revision: bigint): void {
    this.handlers.message(
      toBinary(
        EventSchema,
        create(EventSchema, { payload: { case: "clientPreferencesChanged", value: { revision } } }),
      ),
    );
  }
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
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
  it("an edit made while a save is in flight is sent in the next save", async () => {
    const daemon = new Daemon();
    daemon.readPreferences = async () => preference(1n);
    const { preferences } = setup(daemon);
    await wait();
    const save = deferred<Uint8Array>();
    daemon.savePreferences.mockImplementationOnce(() => save.promise);
    preferences.set("shared", "uiTheme", "nord");
    await wait(200);
    expect(daemon.savePreferences).toHaveBeenCalledTimes(1);
    preferences.set("shared", "uiTheme", "dracula");
    preferences.set("shared", "colorMode", "light");
    save.resolve(preference(2n, { uiTheme: "nord" }));
    await wait();
    expect(preferences.layers.get().shared).toEqual({ uiTheme: "dracula", colorMode: "light" });
    daemon.savePreferences.mockImplementationOnce(async () =>
      preference(3n, { uiTheme: "dracula", colorMode: "light" }),
    );
    await wait(200);
    expect(daemon.savePreferences).toHaveBeenCalledTimes(2);
    expect(daemon.savePreferences.mock.calls[1]?.[0]).toMatchObject({
      expectedRevision: 2n,
      sharedJson: '{"uiTheme":"dracula","colorMode":"light"}',
    });
    await wait(1000);
    expect(daemon.savePreferences).toHaveBeenCalledTimes(2);
    expect(preferences.revision.get()).toBe(3n);
  });

  it("a reconnect during a save drops its reply and re-reads on the new connection", async () => {
    const daemon = new Daemon();
    daemon.readPreferences = async () => preference(1n);
    const { preferences } = setup(daemon);
    await wait();
    const save = deferred<Uint8Array>();
    daemon.savePreferences.mockImplementationOnce(() => save.promise);
    preferences.set("shared", "uiTheme", "nord");
    await wait(200);
    daemon.readPreferences = async () => preference(5n, { colorMode: "dark" });
    const resave = deferred<Uint8Array>();
    daemon.savePreferences.mockImplementationOnce(() => resave.promise);
    daemon.handlers.closed("gone");
    await wait(500);
    expect(daemon.reads).toBe(2);
    expect(daemon.savePreferences).toHaveBeenCalledTimes(2);
    expect(daemon.savePreferences.mock.calls[1]?.[0]).toMatchObject({
      expectedRevision: 5n,
      sharedJson: '{"colorMode":"dark","uiTheme":"nord"}',
    });
    save.resolve(preference(9n, { uiTheme: "stale" }));
    await wait();
    expect(preferences.revision.get()).toBe(5n);
    expect(preferences.layers.get().shared).toEqual({ colorMode: "dark", uiTheme: "nord" });
    resave.resolve(preference(6n, { colorMode: "dark", uiTheme: "nord" }));
    await wait(1000);
    expect(preferences.revision.get()).toBe(6n);
    expect(daemon.savePreferences).toHaveBeenCalledTimes(2);
  });

  it("a newer push from another device re-reads; an older one is ignored", async () => {
    const daemon = new Daemon();
    daemon.readPreferences = async () => preference(3n, { uiTheme: "nord" });
    const { preferences } = setup(daemon);
    await wait();
    expect(daemon.reads).toBe(1);
    daemon.pushRevision(2n);
    daemon.pushRevision(3n);
    await wait(1000);
    expect(daemon.reads).toBe(1);
    daemon.readPreferences = async () => preference(4n, { uiTheme: "dracula" });
    daemon.pushRevision(4n);
    await wait();
    expect(daemon.reads).toBe(2);
    expect(preferences.layers.get().shared).toEqual({ uiTheme: "dracula" });
  });

  it("a read older than the latest pushed revision is discarded and retried", async () => {
    const daemon = new Daemon();
    const read = deferred<Uint8Array>();
    daemon.readPreferences = () => read.promise;
    const { preferences } = setup(daemon);
    await wait();
    daemon.pushRevision(5n);
    read.resolve(preference(4n, { uiTheme: "stale" }));
    await wait();
    expect(preferences.revision.get()).toBeNull();
    expect(preferences.layers.get().shared).toEqual({});
    daemon.readPreferences = async () => preference(5n, { uiTheme: "fresh" });
    await wait(200);
    expect(daemon.reads).toBe(2);
    expect(preferences.revision.get()).toBe(5n);
    expect(preferences.layers.get().shared).toEqual({ uiTheme: "fresh" });
  });

  it("a non-conflict failure sets error and stops retrying until the next change", async () => {
    const daemon = new Daemon();
    daemon.readPreferences = async () => preference(1n);
    const { preferences } = setup(daemon);
    await wait();
    daemon.savePreferences.mockImplementationOnce(async () => {
      throw new DaemonHttpError(500, new Uint8Array(), "PUT preferences: HTTP 500");
    });
    preferences.set("shared", "uiTheme", "nord");
    await wait(200);
    expect(preferences.error.get()).toContain("HTTP 500");
    await wait(2000);
    expect(daemon.savePreferences).toHaveBeenCalledTimes(1);
    expect(preferences.layers.get().shared).toEqual({ uiTheme: "nord" });
    daemon.savePreferences.mockImplementationOnce(async () => preference(2n, { uiTheme: "nord", colorMode: "light" }));
    preferences.set("shared", "colorMode", "light");
    await wait(200);
    expect(daemon.savePreferences).toHaveBeenCalledTimes(2);
    expect(daemon.savePreferences.mock.calls[1]?.[0].sharedJson).toBe('{"uiTheme":"nord","colorMode":"light"}');
    expect(preferences.error.get()).toBeNull();
  });

  it("switching endpoints clears the cached layers", async () => {
    const daemon = new Daemon();
    daemon.endpointIdentity = 1;
    daemon.readPreferences = async () => preference(1n, { uiTheme: "nord" }, { sidebarWidth: 300 });
    const { preferences } = setup(daemon);
    await wait();
    expect(preferences.layers.get()).toEqual({ shared: { uiTheme: "nord" }, device: { sidebarWidth: 300 } });
    const read = deferred<Uint8Array>();
    daemon.readPreferences = () => read.promise;
    daemon.endpointIdentity = 2;
    daemon.handlers.closed("gone");
    await wait(500);
    expect(preferences.layers.get()).toEqual({ shared: {}, device: {} });
    read.resolve(preference(7n, { colorMode: "light" }));
    await wait();
    expect(preferences.layers.get()).toEqual({ shared: { colorMode: "light" }, device: {} });
  });

  it("restores the cached layers before the daemon answers", async () => {
    const daemon = new Daemon();
    daemon.readPreferences = async () => preference(1n, { uiTheme: "nord" });
    setup(daemon);
    await wait();
    const offline = new PreferencesService(new Hub(new Daemon()), "desktop");
    expect(offline.layers.get().shared).toEqual({ uiTheme: "nord" });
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

it("color mode picks the dark or the light theme, each with its own default", () => {
  expect(activeSlot({}, true)).toBe("light");
  expect(activeSlot({}, false)).toBe("dark");
  expect(activeSlot({ colorMode: "light" }, false)).toBe("light");
  expect(activeSlot({ colorMode: "system" }, true)).toBe("light");
  expect(activeSlot({ colorMode: "system" }, false)).toBe("dark");
  expect(uiPalette({}, "dark")?.id).toBe("slopworld-basalt");
  expect(uiPalette({}, "light")?.id).toBe("adwaita-light");
  const chosen = { uiThemeDark: "nord", uiThemeLight: "tango-light" };
  expect(uiPalette(chosen, "dark")?.id).toBe("nord");
  expect(uiPalette(chosen, "light")?.id).toBe("tango-light");
  // A theme that no longer exists falls back to the slot's default, never to no theme.
  expect(uiPalette({ uiThemeLight: "gone" }, "light")?.id).toBe("adwaita-light");
});

it("the terminal matches the active UI theme unless it names its own", () => {
  const shared = { uiThemeDark: "nord", uiThemeLight: "solarized-light" };
  const colors = (id: string) => terminalPalette({ terminalTheme: id }, "dark").theme;
  expect(terminalPalette(shared, "light").theme).toEqual(colors("solarized-light"));
  expect(terminalPalette(shared, "dark").theme).toEqual(colors("nord"));
  expect(terminalPalette({ ...shared, terminalTheme: "dracula" }, "light").theme).toEqual(colors("dracula"));
});
