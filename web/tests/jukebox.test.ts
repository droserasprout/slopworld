import { create, fromBinary, type MessageInitShape, toBinary } from "@bufbuild/protobuf";
import { expect, it, vi } from "vitest";
import { JukeboxService, likeStamp, navigate, titleParts } from "../src/app/services/jukebox";
import { Hub } from "../src/hub/hub";
import { Value } from "../src/hub/value";
import { LocalPlayback } from "../src/platform/audio";
import {
  AudioStateSchema,
  EventSchema,
  JukeboxCatalogSchema,
  JukeboxLikeSchema,
  LibrespotResultSchema,
  RecognizeReqSchema,
  RecognizeResultSchema,
  SessionResultSchema,
} from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, SocketHandlers, Transport } from "../src/transport/types";
// Imported statically: a cold dynamic import of a whole view can exceed the test timeout.
import { historyStatus, likeKey, likeMatches } from "../src/views/jukebox/JukeboxHistory";
import { deviceLabel } from "../src/views/settings/pages/audio";
import { fromBinaryClient } from "./support";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

const settle = () => new Promise<void>((done) => setTimeout(done, 0));
const catalog = (id: string) =>
  toBinary(
    JukeboxCatalogSchema,
    create(JukeboxCatalogSchema, {
      stations: [{ id, metadata: { name: id }, defaultRate: 128, streams: [{ key: "main", rate: 128 }] }],
    }),
  );

class Daemon implements Transport {
  kind: Transport["kind"] = "browser";
  readonly sent: ReturnType<typeof fromBinaryClient>[] = [];
  readonly reads: string[] = [];
  readonly answers = new Map<string, Promise<Uint8Array>>();
  readonly sockets: SocketHandlers[] = [];
  readonly bodies = new Map<string, Uint8Array>();

  async http(_method: string, path: string, body?: Uint8Array): Promise<Uint8Array> {
    this.reads.push(path);
    if (body) this.bodies.set(path, body);
    return this.answers.get(path) ?? new Uint8Array();
  }

  async connect(socket: SocketHandlers): Promise<DaemonSocket> {
    this.sockets.push(socket);
    // Like `send_initial_snapshot`: the catalog and the shared audio state follow the open socket.
    setTimeout(async () => {
      const stations = fromBinary(JukeboxCatalogSchema, await (this.answers.get("/api/jukebox") ?? new Uint8Array()));
      const audio = fromBinary(AudioStateSchema, await (this.answers.get("/api/audio") ?? new Uint8Array()));
      if (this.sockets.at(-1) !== socket) return;
      socket.message(toBinary(EventSchema, create(EventSchema, { payload: { case: "jukebox", value: stations } })));
      socket.message(toBinary(EventSchema, create(EventSchema, { payload: { case: "audio", value: audio } })));
    }, 0);
    return { send: (bytes) => this.sent.push(fromBinaryClient(bytes)), close() {} };
  }

  push(payload: MessageInitShape<typeof EventSchema>["payload"]): void {
    this.sockets.at(-1)!.message(toBinary(EventSchema, create(EventSchema, { payload })));
  }
}

class Decoder extends EventTarget {
  src = "";
  error: { code: number } | null = null;
  volume = 0;
  paused = false;
  released = false;

  constructor(readonly start = Promise.resolve()) {
    super();
  }

  play(): Promise<void> {
    return this.start;
  }
  pause(): void {
    this.paused = true;
  }
  removeAttribute(name: string): void {
    if (name === "src") this.src = "";
  }
  load(): void {
    this.released = true;
  }
}

/** The device preference layer, in memory. */
function devicePreferences(device: Record<string, unknown> = {}) {
  const layers = new Value({ shared: {} as Record<string, unknown>, device });
  return {
    layers,
    set(scope: "shared" | "device", key: string, value: unknown) {
      layers.set({ ...layers.get(), [scope]: { ...layers.get()[scope], [key]: value } });
    },
    reset(scope: "shared" | "device", key: string) {
      const { [key]: _gone, ...rest } = layers.get()[scope];
      layers.set({ ...layers.get(), [scope]: rest });
    },
  };
}

async function fixture(radio?: LocalPlayback, preferences = devicePreferences()) {
  const daemon = new Daemon();
  daemon.answers.set("/api/jukebox", Promise.resolve(catalog("station")));
  const hub = new Hub(daemon, { setTimeout: () => 0, clearTimeout() {} });
  const jukebox = new JukeboxService(hub, preferences, radio);
  hub.start();
  await settle();
  daemon.push({ case: "capabilities", value: { audioPlayback: true, radioRelay: true, ncspot: true } });
  return { daemon, hub, jukebox, preferences };
}

it("keeps this device's jukebox settings in the device preferences and follows changes there", async () => {
  const saved = new Map<string, string>();
  const preferences = devicePreferences({ radioOutput: "local", radioVolume: 0.25, radio: "station:main" });
  const daemon = new Daemon();
  daemon.answers.set("/api/jukebox", Promise.resolve(catalog("station")));
  const hub = new Hub(daemon, { setTimeout: () => 0, clearTimeout() {} });
  const storage = {
    getItem: (key: string) => saved.get(key) ?? null,
    setItem: (key: string, value: string) => saved.set(key, value),
  } as unknown as Storage;
  const jukebox = new JukeboxService(hub, preferences, undefined, storage);
  expect([jukebox.output.get(), jukebox.playback.get().volume, jukebox.selection.get()]).toEqual([
    "local",
    0.25,
    { station: "station", stream: "main" },
  ]);

  jukebox.setVolume(0.75);
  jukebox.mute(true);
  jukebox.setHidden("spotify", true);
  expect(preferences.layers.get().device).toMatchObject({
    radioVolume: 0.75,
    radioMute: true,
    radioHiddenSources: ["spotify"],
  });
  jukebox.setHidden("spotify", false);
  jukebox.resetVolume();
  jukebox.resetMute();
  expect(preferences.layers.get().device).not.toHaveProperty("radioVolume");
  expect(preferences.layers.get().device).not.toHaveProperty("radioMute");
  expect(preferences.layers.get().device).not.toHaveProperty("radioHiddenSources");
  expect([jukebox.playback.get().volume, jukebox.muted.get()]).toEqual([0.5, false]);

  // Another client of this device, or the daemon, changes them.
  preferences.set("device", "radioVolume", 0.1);
  preferences.set("device", "radioHiddenSources", ["station"]);
  expect([jukebox.playback.get().volume, jukebox.hidden.get()]).toEqual([0.1, ["station"]]);
  jukebox.resetOutput();
  expect(jukebox.output.get()).toBe("host");
  expect(preferences.layers.get().device).not.toHaveProperty("radioOutput");

  // The browser keeps only what the device preferences do not hold.
  jukebox.setNotices(true);
  expect(JSON.parse(saved.get("slopworld.jukebox")!)).toEqual({ notices: true, playing: false });
});

it("on desktop, plays the server player again when the first state after a restart finds it stopped", async () => {
  const saved = new Map<string, string>([["slopworld.jukebox", JSON.stringify({ playing: true })]]);
  const storage = {
    getItem: (key: string) => saved.get(key) ?? null,
    setItem: (key: string, value: string) => saved.set(key, value),
  } as unknown as Storage;
  const start = async (kind: Transport["kind"]) => {
    const daemon = new Daemon();
    daemon.kind = kind;
    daemon.answers.set("/api/jukebox", Promise.resolve(catalog("station")));
    daemon.answers.set("/api/audio", Promise.resolve(toBinary(AudioStateSchema, create(AudioStateSchema, {}))));
    const hub = new Hub(daemon, { setTimeout: () => 0, clearTimeout() {} });
    const jukebox = new JukeboxService(hub, devicePreferences(), undefined, storage);
    hub.start();
    await settle();
    daemon.push({ case: "capabilities", value: { audioPlayback: true } });
    return { daemon, hub, jukebox };
  };
  const plays = (daemon: Daemon) =>
    daemon.sent.filter(
      ({ payload }) =>
        payload.case === "audio" && payload.value.change.case === "transport" && payload.value.change.value === "play",
    ).length;
  const browser = await start("browser");
  expect(plays(browser.daemon)).toBe(0);
  browser.hub.stop();

  const desktop = await start("tauri");
  expect(plays(desktop.daemon)).toBe(1);
  // Later states are remembered, not resumed: a stop elsewhere stays stopped.
  desktop.daemon.push({ case: "audio", value: { active: true, playing: true } });
  expect(JSON.parse(saved.get("slopworld.jukebox")!).playing).toBe(true);
  desktop.daemon.push({ case: "audio", value: {} });
  expect(JSON.parse(saved.get("slopworld.jukebox")!).playing).toBe(false);
  expect(plays(desktop.daemon)).toBe(1);
  desktop.hub.stop();
});

it("applies a jukebox push to the catalog, refreshes presets, and drops superseded catalog reads", async () => {
  const { daemon, hub, jukebox } = await fixture();
  const release = jukebox.presets.retain();
  const stale = deferred<Uint8Array>();
  daemon.answers.set("/api/jukebox", stale.promise);
  const oldRead = jukebox.catalog.refresh();
  daemon.answers.set("/api/jukebox/presets", Promise.resolve(catalog("editable")));
  // The push carries the whole catalog.
  daemon.push({ case: "jukebox", value: { stations: [{ id: "pushed" }] } });
  await settle();
  stale.resolve(catalog("stale"));
  await oldRead;
  expect(jukebox.catalog.value.get()?.map(({ id }) => id)).toEqual(["pushed"]);
  expect(jukebox.presets.value.get()?.map(({ id }) => id)).toEqual(["editable"]);
  expect(daemon.reads.filter((path) => path === "/api/jukebox/presets")).toHaveLength(2);
  release();
  hub.stop();
});

it("uses live audio updates and discards a snapshot from the disconnected generation", async () => {
  const { daemon, hub, jukebox } = await fixture();
  const stale = deferred<Uint8Array>();
  daemon.answers.set("/api/audio", stale.promise);
  const pending = jukebox.shared.refresh();
  daemon.push({ case: "audio", value: { playing: true, title: "Live title" } });
  expect(jukebox.playback.get().title).toBe("Live title");
  hub.stop();
  expect(jukebox.playback.get().title).toBe("");
  daemon.answers.set(
    "/api/audio",
    Promise.resolve(
      toBinary(
        AudioStateSchema,
        create(AudioStateSchema, {
          playing: true,
          title: "Reconnected",
        }),
      ),
    ),
  );
  hub.start();
  await settle();
  stale.resolve(toBinary(AudioStateSchema, create(AudioStateSchema, { title: "Old title" })));
  await pending;
  expect(jukebox.playback.get().title).toBe("Reconnected");
  hub.stop();
});

it("ignores a late Spotify terminal reply after switching output", async () => {
  const { daemon, hub, jukebox } = await fixture();
  const opening = deferred<Uint8Array>();
  daemon.answers.set("/api/ncspot", opening.promise);
  const opened: string[] = [];
  const request = jukebox.openSpotify((session) => opened.push(session));
  expect(jukebox.openingSpotify.get()).toBe(true);
  jukebox.setOutput("local");
  opening.resolve(toBinary(SessionResultSchema, create(SessionResultSchema, { ok: true, session: "spotify" })));
  await request;
  expect(opened).toEqual([]);
  expect(jukebox.openingSpotify.get()).toBe(false);
  hub.stop();
});

it("releases local streams on output switch and disconnect, ignoring a canceled title", async () => {
  const decoders: Decoder[] = [];
  const oldTitle = deferred<Response>();
  const requests: { url: string; signal?: AbortSignal | null }[] = [];
  const radio = new LocalPlayback(
    () => {
      const decoder = new Decoder();
      decoders.push(decoder);
      return decoder as unknown as HTMLAudioElement;
    },
    async (url: RequestInfo | URL, options?: RequestInit) => {
      requests.push({ url: String(url), signal: options?.signal });
      return oldTitle.promise;
    },
    () => `listener-${decoders.length}`,
  );
  const { daemon, hub, jukebox } = await fixture(radio);
  jukebox.setOutput("local");
  jukebox.setVolume(0.28);
  jukebox.playStation("station", "main");
  await settle();
  expect(decoders[0]!.src).toContain("media/radio?station=station&stream=main&listener=");
  expect(decoders[0]!.volume).toBe(0.28);
  expect(requests[0]!.url).toContain("media/radio/title?listener=");
  expect(jukebox.playback.get().phase).toBe("playing");
  expect(daemon.sent).toEqual([]);
  jukebox.setOutput("host");
  expect(decoders[0]!.released).toBe(true);
  expect(requests[0]!.signal?.aborted).toBe(true);
  oldTitle.resolve(Response.json({ title: "Retired title" }));
  await settle();
  expect(jukebox.playback.get().title).toBe("");
  jukebox.pickOst();
  expect(daemon.sent.at(-1)?.payload).toMatchObject({
    case: "audio",
    value: { change: { case: "transport", value: "ost" } },
  });
  jukebox.setOutput("local");
  jukebox.play();
  await settle();
  daemon.sockets.at(-1)!.closed("network offline");
  expect(decoders[1]!.released).toBe(true);
  expect(jukebox.playback.get().phase).toBe("idle");
  hub.stop();
  hub.start();
  await settle();
  expect(jukebox.output.get()).toBe("local");
  expect(decoders).toHaveLength(2);
  hub.stop();
});

it("exposes a gesture state and starts a fresh media attempt on click", async () => {
  const blocked = deferred<void>();
  let count = 0;
  const radio = new LocalPlayback(
    () => {
      const decoder = new Decoder(
        count++ === 0
          ? blocked.promise.then(() => {
              throw new DOMException("Gesture required", "NotAllowedError");
            })
          : Promise.resolve(),
      );
      return decoder as unknown as HTMLAudioElement;
    },
    async () => Response.json({ title: "A track" }),
  );
  const { hub, jukebox } = await fixture(radio);
  jukebox.setOutput("local");
  jukebox.playStation("station", "main");
  blocked.resolve();
  await settle();
  expect(jukebox.playback.get().phase).toBe("gesture");
  jukebox.toggle();
  await settle();
  expect(count).toBe(2);
  expect(jukebox.playback.get()).toMatchObject({ phase: "playing", title: "A track" });
  jukebox.closeLocal();
  expect(jukebox.playback.get().phase).toBe("idle");
  hub.stop();
});

it("polls the title with the browser's fetch called unbound", async () => {
  // Browsers reject `fetch` invoked as another object's method ("Illegal invocation").
  const fetch = vi.fn(function (this: unknown) {
    if (this !== undefined && this !== globalThis) return Promise.reject(new TypeError("Illegal invocation"));
    return Promise.resolve(Response.json({ title: "Artist - Song" }));
  });
  vi.stubGlobal("fetch", fetch);
  try {
    const radio = new LocalPlayback(() => new Decoder() as unknown as HTMLAudioElement);
    const { hub, jukebox } = await fixture(radio);
    jukebox.setOutput("local");
    jukebox.playStation("station", "main");
    await settle();
    expect(fetch).toHaveBeenCalled();
    expect(jukebox.playback.get()).toMatchObject({ phase: "playing", title: "Artist - Song" });
    jukebox.closeLocal();
    hub.stop();
  } finally {
    vi.unstubAllGlobals();
  }
});

const stations = (...entries: { id: string; rates: number[]; playlist?: boolean }[]) =>
  toBinary(
    JukeboxCatalogSchema,
    create(JukeboxCatalogSchema, {
      stations: entries.map(({ id, rates, playlist }) => ({
        id,
        metadata: { name: id.toUpperCase() },
        defaultRate: rates[0],
        streams: rates.map((rate) => ({ key: playlist ? "main" : String(rate), rate, playlist })),
      })),
    }),
  );

function decoders() {
  const made: Decoder[] = [];
  const radio = new LocalPlayback(
    () => {
      const decoder = new Decoder();
      made.push(decoder);
      return decoder as unknown as HTMLAudioElement;
    },
    async () => Response.json({ title: "terry fail - pace" }),
    () => `listener-${made.length}`,
  );
  return { made, radio };
}

async function localFixture(catalogBytes: Uint8Array) {
  const { made, radio } = decoders();
  const setup = await fixture(radio);
  setup.daemon.push({ case: "jukebox", value: fromBinary(JukeboxCatalogSchema, catalogBytes) });
  setup.jukebox.setOutput("local");
  return { ...setup, made };
}

it("plays the OST station locally by default, one playlist entry at a time", async () => {
  const { hub, jukebox, daemon, made, preferences } = await localFixture(
    stations({ id: "ost", rates: [192], playlist: true }, { id: "radio", rates: [128] }),
  );
  jukebox.play();
  await settle();
  const first = new URL(made[0]!.src, "http://client");
  expect(first.pathname).toBe("/media/radio");
  expect(Object.fromEntries(first.searchParams)).toMatchObject({ station: "ost", stream: "main", entry: "0" });
  expect(jukebox.playback.get()).toMatchObject({ phase: "playing", label: "OST", title: "terry fail - pace" });
  expect(daemon.sent).toEqual([]);
  // The end of an entry starts the next one; the relay wraps past the last. Like any
  // start, it unmutes: a mute flag restored from preferences must not outlive audible play.
  preferences.set("device", "radioMute", true);
  expect(jukebox.muted.get()).toBe(true);
  made[0]!.dispatchEvent(new Event("ended"));
  await settle();
  expect(made[0]!.released).toBe(true);
  expect(new URL(made[1]!.src, "http://client").searchParams.get("entry")).toBe("1");
  expect([jukebox.muted.get(), preferences.layers.get().device.radioMute]).toEqual([false, false]);
  // Choosing the station again starts over at its first entry only after a switch.
  jukebox.playStation("radio", "128");
  jukebox.pickOst();
  await settle();
  expect(new URL(made.at(-1)!.src, "http://client").searchParams.get("entry")).toBe("0");
  hub.stop();
});

it("reconnects a live station that ends or drops, with backoff, instead of advancing", async () => {
  const { hub, jukebox, made } = await localFixture(stations({ id: "radio", rates: [128] }));
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  try {
    jukebox.playStation("radio", "128");
    await vi.advanceTimersByTimeAsync(0);
    const src = (decoder: Decoder) => new URL(decoder.src, "http://client").searchParams;
    expect(src(made[0]!).has("entry")).toBe(false);
    made[0]!.dispatchEvent(new Event("ended"));
    expect(made[0]!.released).toBe(true);
    expect(jukebox.playback.get().phase).toBe("starting");
    await vi.advanceTimersByTimeAsync(999);
    expect(made).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    // The same stream again, under a fresh listener identity.
    expect(made).toHaveLength(2);
    expect(src(made[1]!).get("stream")).toBe("128");
    expect(src(made[1]!).get("listener")).not.toBe(src(made[0]!).get("listener"));
    expect(jukebox.playback.get().phase).toBe("playing");
    // Thirty seconds of playback, with no user action, restores the budget: the next drop
    // waits 1 s again, not 2 s.
    await vi.advanceTimersByTimeAsync(30_000);
    made[1]!.error = { code: 2 };
    made[1]!.dispatchEvent(new Event("error"));
    await vi.advanceTimersByTimeAsync(1000);
    expect(made).toHaveLength(3);
    // A stream that keeps dropping runs through the rest of the schedule, then gives up.
    for (const [index, delay] of [2000, 5000, 5000, 5000].entries()) {
      made[index + 2]!.error = { code: 2 };
      made[index + 2]!.dispatchEvent(new Event("error"));
      expect(jukebox.playback.get().phase).toBe("starting");
      await vi.advanceTimersByTimeAsync(delay - 1);
      expect(made).toHaveLength(index + 3);
      await vi.advanceTimersByTimeAsync(1);
      expect(made).toHaveLength(index + 4);
    }
    made[6]!.dispatchEvent(new Event("ended"));
    expect(jukebox.playback.get().phase).toBe("error");
    await vi.advanceTimersByTimeAsync(60_000);
    expect(made).toHaveLength(7);
    // Pause cancels a pending reconnect.
    jukebox.play();
    await vi.advanceTimersByTimeAsync(0);
    made[7]!.error = { code: 2 };
    made[7]!.dispatchEvent(new Event("error"));
    jukebox.pause();
    await vi.advanceTimersByTimeAsync(10_000);
    expect(made).toHaveLength(8);
    hub.stop();
  } finally {
    vi.useRealTimers();
  }
});

it("keeps reconnecting while the relay refuses a stream that already played here", async () => {
  const made: Decoder[] = [];
  const gates: { resolve: (failure?: string) => void }[] = [];
  const radio = new LocalPlayback(
    () => {
      const gate = deferred<string | undefined>();
      gates.push(gate);
      const decoder = new Decoder(
        gate.promise.then((failure) => {
          if (failure) throw new DOMException("Playback failed", failure);
        }),
      );
      made.push(decoder);
      return decoder as unknown as HTMLAudioElement;
    },
    async () => Response.json({ title: "" }),
    () => `listener-${made.length}`,
  );
  const setup = await fixture(radio);
  setup.daemon.push({
    case: "jukebox",
    value: fromBinary(JukeboxCatalogSchema, stations({ id: "radio", rates: [128, 64] })),
  });
  const { hub, jukebox } = setup;
  jukebox.setOutput("local");
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  try {
    const stream = (decoder: Decoder) => new URL(decoder.src, "http://client").searchParams.get("stream");
    jukebox.playStation("radio", "128");
    gates[0]!.resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(jukebox.playback.get().phase).toBe("playing");
    made[0]!.error = { code: 2 };
    made[0]!.dispatchEvent(new Event("error"));
    await vi.advanceTimersByTimeAsync(1000);
    expect(made).toHaveLength(2);
    // The upstream is still down: the relay's 502 surfaces as code 4. That is not a format
    // problem for a stream that played, so the schedule continues on the same stream.
    made[1]!.error = { code: 4 };
    made[1]!.dispatchEvent(new Event("error"));
    expect(jukebox.playback.get().phase).toBe("starting");
    expect(made).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(2000);
    expect(made).toHaveLength(3);
    expect(stream(made[2]!)).toBe("128");
    // A rejected play() on a reconnect attempt waits for the next one too.
    gates[2]!.resolve("NotSupportedError");
    await vi.advanceTimersByTimeAsync(0);
    expect(jukebox.playback.get().phase).toBe("starting");
    await vi.advanceTimersByTimeAsync(5000);
    expect(made).toHaveLength(4);
    gates[3]!.resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(jukebox.playback.get().phase).toBe("playing");
    // A fresh play that cannot decode still falls back to the next rate at once.
    jukebox.playStation("radio", "128");
    made[4]!.error = { code: 4 };
    made[4]!.dispatchEvent(new Event("error"));
    expect(made).toHaveLength(6);
    expect(stream(made[5]!)).toBe("64");
    hub.stop();
  } finally {
    vi.useRealTimers();
  }
});

it("retries a playlist entry that drops instead of skipping or stopping", async () => {
  const { hub, jukebox, made } = await localFixture(stations({ id: "ost", rates: [192], playlist: true }));
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  try {
    jukebox.play();
    await vi.advanceTimersByTimeAsync(0);
    made[0]!.error = { code: 2 };
    made[0]!.dispatchEvent(new Event("error"));
    await vi.advanceTimersByTimeAsync(1000);
    expect(new URL(made[1]!.src, "http://client").searchParams.get("entry")).toBe("0");
    expect(jukebox.playback.get().phase).toBe("playing");
    hub.stop();
  } finally {
    vi.useRealTimers();
  }
});

it("steps through visible stations locally at the closest rate, lower on a tie", async () => {
  const { hub, jukebox, made } = await localFixture(
    stations({ id: "one", rates: [128] }, { id: "hidden", rates: [128] }, { id: "two", rates: [96, 160] }),
  );
  jukebox.setHidden("hidden", true);
  const playing = () => Object.fromEntries(new URL(made.at(-1)!.src, "http://client").searchParams);
  jukebox.playStation("one", "128");
  jukebox.next();
  expect(playing()).toMatchObject({ station: "two", stream: "96" });
  jukebox.next();
  expect(playing()).toMatchObject({ station: "one", stream: "128" });
  jukebox.previous();
  expect(playing()).toMatchObject({ station: "two" });
  jukebox.shuffle();
  expect(playing()).toMatchObject({ station: "one" });
  hub.stop();
});

it("sends server transport with this client's hidden sources", async () => {
  const { daemon, hub, jukebox } = await fixture();
  jukebox.setHidden("station", true);
  for (const [run, action] of [
    [() => jukebox.previous(), "previous"],
    [() => jukebox.next(), "next"],
    [() => jukebox.shuffle(), "shuffle"],
    [() => jukebox.pickOst(), "ost"],
  ] as const) {
    run();
    expect(daemon.sent.at(-1)?.payload).toMatchObject({
      case: "audio",
      value: { change: { case: "transport", value: action } },
    });
  }
  expect(daemon.sent.at(-2)?.payload).toMatchObject({ value: { hiddenSources: ["station"] } });
  hub.stop();
});

it("navigates: wraps, and shuffle never repeats", () => {
  expect(navigate(3, 2, "next")).toBe(0);
  expect(navigate(3, 0, "previous")).toBe(2);
  expect(navigate(3, -1, "previous")).toBe(2);
  expect(navigate(0, 0, "next")).toBe(-1);
  for (const roll of [0, 0.4, 0.99]) expect(navigate(3, 1, "shuffle", () => roll)).not.toBe(1);
});

it("formats a station title with its regex, case-insensitive, needing both groups", () => {
  const regex = "^(?<artist>.+?) - (?<title>.+)$";
  expect(titleParts(regex, " Air - La Femme d'Argent ")).toEqual({ artist: "Air", title: "La Femme d'Argent" });
  expect(titleParts("^(?<ARTIST>x)", "x")).toBeUndefined();
  expect(titleParts(regex, "no separator")).toBeUndefined();
  expect(titleParts("(", "anything")).toBeUndefined();
  expect(likeStamp(new Date(Date.UTC(2026, 11, 4, 10, 5, 7, 123)))).toBe("2026-12-04T10:05:07Z");
});

async function playingStation() {
  const fixtureState = await fixture();
  const { daemon, jukebox } = fixtureState;
  daemon.answers.set(
    "/api/jukebox",
    Promise.resolve(
      toBinary(
        JukeboxCatalogSchema,
        create(JukeboxCatalogSchema, {
          stations: [
            {
              id: "station",
              metadata: { name: "Station", titleRegex: "^(?<artist>.+?) - (?<title>.+)$" },
              defaultRate: 128,
              streams: [{ key: "main", rate: 128 }],
            },
          ],
        }),
      ),
    ),
  );
  await jukebox.catalog.refresh();
  const audio = (title: string) =>
    daemon.push({
      case: "audio",
      value: {
        playing: true,
        active: true,
        title,
        selection: { station: "station", stream: "main" },
      },
    });
  audio("Raw Artist - Raw Song");
  return { ...fixtureState, audio };
}

it("likes the formatted parts and keeps the station's own values as the original", async () => {
  const { daemon, jukebox } = await playingStation();
  expect(jukebox.playback.get().title).toBe("Raw Artist - Raw Song");
  await jukebox.tracks.like();
  const like = fromBinary(JukeboxLikeSchema, daemon.bodies.get("/api/jukebox/likes")!);
  expect(like).toMatchObject({
    source: "Station",
    artist: "Raw Artist",
    title: "Raw Song",
    originalArtist: "Raw Artist",
    originalTitle: "Raw Artist - Raw Song",
  });
});

it("applies a recognition only while the same track plays, and likes the recognized song", async () => {
  const { daemon, jukebox, audio } = await playingStation();
  const reply = deferred<Uint8Array>();
  daemon.answers.set("/api/jukebox/recognize", reply.promise);
  const running = jukebox.tracks.recognize();
  expect(jukebox.tracks.recognition.get().running).toBe(true);
  expect(fromBinary(RecognizeReqSchema, daemon.bodies.get("/api/jukebox/recognize")!)).toMatchObject({
    station: "station",
    stream: "main",
  });
  reply.resolve(toBinary(RecognizeResultSchema, create(RecognizeResultSchema, { artist: "Real", title: "Song" })));
  await running;
  expect(jukebox.playback.get()).toMatchObject({ title: "Real - Song", recognized: true });
  await jukebox.tracks.like();
  expect(fromBinary(JukeboxLikeSchema, daemon.bodies.get("/api/jukebox/likes")!)).toMatchObject({
    artist: "Real",
    title: "Song",
    originalTitle: "Raw Artist - Raw Song",
  });

  // The next track drops the recognized song; a late result for the old one is refused.
  audio("Next - Track");
  expect(jukebox.playback.get()).toMatchObject({ title: "Next - Track", recognized: false });
  const late = deferred<Uint8Array>();
  daemon.answers.set("/api/jukebox/recognize", late.promise);
  const stale = jukebox.tracks.recognize();
  audio("Third - Track");
  late.resolve(toBinary(RecognizeResultSchema, create(RecognizeResultSchema, { artist: "Old", title: "Result" })));
  await stale;
  expect(jukebox.playback.get()).toMatchObject({ title: "Third - Track", recognized: false });
  expect(jukebox.tracks.recognition.get()).toEqual({
    running: false,
    error: "track changed before recognition finished",
  });
});

it("cancels a recognition without applying its result", async () => {
  const { daemon, jukebox } = await playingStation();
  const reply = deferred<Uint8Array>();
  daemon.answers.set("/api/jukebox/recognize", reply.promise);
  const running = jukebox.tracks.recognize();
  jukebox.tracks.cancelRecognition();
  expect(jukebox.tracks.recognition.get()).toEqual({ running: false, error: "" });
  reply.resolve(toBinary(RecognizeResultSchema, create(RecognizeResultSchema, { artist: "A", title: "B" })));
  await running;
  expect(jukebox.playback.get().recognized).toBe(false);
});

it("plays Spotify here one track per response, following on and waiting while nothing plays", async () => {
  const { hub, jukebox, daemon, made } = await localFixture(stations({ id: "radio", rates: [128] }));
  daemon.push({
    case: "capabilities",
    value: { audioPlayback: true, radioRelay: true, librespot: true, hostname: "tank" },
  });
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  try {
    daemon.answers.set(
      "/api/librespot",
      Promise.resolve(
        toBinary(
          LibrespotResultSchema,
          create(LibrespotResultSchema, { ok: true, session: "spotify-device", signIn: true }),
        ),
      ),
    );
    const opened: string[] = [];
    await jukebox.playSpotifyHere((session) => opened.push(session));
    // A device that still needs its sign-in opens its terminal.
    expect(opened).toEqual(["spotify-device"]);
    expect(jukebox.currentSource()).toBe("spotify");
    await vi.advanceTimersByTimeAsync(0);
    const first = new URL(made[0]!.src, "http://client");
    expect(first.pathname).toBe("/media/spotify");
    const follow = first.searchParams.get("follow");
    expect(follow).toBeTruthy();
    expect(jukebox.playback.get()).toMatchObject({ label: "Spotify", spotify: true });

    // The end of a track asks for the next one with the same identity.
    made[0]!.dispatchEvent(new Event("ended"));
    await vi.advanceTimersByTimeAsync(0);
    expect(new URL(made[1]!.src, "http://client").searchParams.get("follow")).toBe(follow);

    // 204 (nothing playing) is retried after a pause instead of failing.
    made[1]!.error = { code: 4 };
    made[1]!.dispatchEvent(new Event("error"));
    expect(jukebox.playback.get().phase).toBe("starting");
    expect(made).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(1000);
    expect(made).toHaveLength(3);

    // Pausing cancels a pending retry; Spotify apps choose tracks, so Next does nothing here.
    made[2]!.error = { code: 4 };
    made[2]!.dispatchEvent(new Event("error"));
    jukebox.pause();
    await vi.advanceTimersByTimeAsync(5000);
    expect(made).toHaveLength(3);
    jukebox.next();
    expect(made).toHaveLength(3);
    hub.stop();
  } finally {
    vi.useRealTimers();
  }
});

it("labels audio devices: system routes by name, others by name and id", () => {
  expect(deviceLabel({ id: "pulse", name: "pulse" })).toBe("PulseAudio");
  expect(deviceLabel({ id: "default" })).toBe("System default");
  expect(deviceLabel({ id: "hw:1,0", name: "hw:1,0" })).toBe("hw:1,0");
  expect(deviceLabel({ id: "alsa_output.usb", name: "USB DAC" })).toBe("USB DAC (alsa_output.usb)");
});

it("searches liked songs by any shown field, ignoring case, with an N of M count", () => {
  const like = (artist: string, title: string, source = "Radio X") =>
    create(JukeboxLikeSchema, { at: "2026-12-04T10:00:00Z", source, artist, title, originalTitle: `${title} (edit)` });
  const likes = [like("Boards of Canada", "Roygbiv"), like("Aphex Twin", "Xtal"), like("Autechre", "Bike", "FIP")];
  const matching = (query: string) => likes.filter((each) => likeMatches(each, query)).map((each) => each.title);
  expect(matching("  canada ")).toEqual(["Roygbiv"]);
  expect(matching("XTAL")).toEqual(["Xtal"]);
  expect(matching("fip")).toEqual(["Bike"]);
  expect(matching("bike (edit)")).toEqual(["Bike"]);
  expect(matching("2026-12-04")).toHaveLength(3);
  expect(matching("")).toHaveLength(3);
  expect(likeMatches(likes[0]!, "4 dec", "4 Dec 2026, 10:00")).toBe(true);

  expect(historyStatus(3, 3, "/likes.toml")).toBe("3 tracks  -  /likes.toml");
  expect(historyStatus(3, 1, "/likes.toml")).toBe("1 of 3 tracks");
  expect(historyStatus(0, 0, "/likes.toml")).toBe("No likes yet  -  /likes.toml");

  expect(likeKey(like("Aphex Twin", "Xtal"))).toBe(likeKey(likes[1]!));
  expect(likeKey(likes[0]!)).not.toBe(likeKey(likes[1]!));
});
