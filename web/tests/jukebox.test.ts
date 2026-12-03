import { create, fromBinary, toBinary, type MessageInitShape } from "@bufbuild/protobuf";
import { expect, it } from "vitest";
import { JukeboxService } from "../src/app/services/jukebox";
import { Hub } from "../src/hub/hub";
import { RadioPlayback } from "../src/platform/audio";
import {
  AudioStateSchema, EventSchema, JukeboxCatalogSchema, SessionResultSchema,
} from "../src/protocol/gen/slopworld_pb";
import type { DaemonSocket, SocketHandlers, Transport } from "../src/transport/types";
import { fromBinaryClient } from "./support";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

const settle = () => new Promise<void>((done) => setTimeout(done, 0));
const catalog = (id: string) => toBinary(JukeboxCatalogSchema, create(JukeboxCatalogSchema, {
  stations: [{ id, metadata: { name: id }, defaultRate: 128, streams: [{ key: "main", rate: 128 }] }],
}));

class Daemon implements Transport {
  readonly kind = "browser";
  readonly sent: ReturnType<typeof fromBinaryClient>[] = [];
  readonly reads: string[] = [];
  readonly answers = new Map<string, Promise<Uint8Array>>();
  readonly sockets: SocketHandlers[] = [];

  async http(_method: string, path: string): Promise<Uint8Array> {
    this.reads.push(path);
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
  volume = 0;
  paused = false;
  released = false;

  constructor(readonly start = Promise.resolve()) { super(); }

  play(): Promise<void> { return this.start; }
  pause(): void { this.paused = true; }
  removeAttribute(name: string): void { if (name === "src") this.src = ""; }
  load(): void { this.released = true; }
}

async function fixture(radio?: RadioPlayback) {
  const daemon = new Daemon();
  daemon.answers.set("/api/jukebox", Promise.resolve(catalog("station")));
  const hub = new Hub(daemon, { setTimeout: () => 0, clearTimeout() {} });
  const jukebox = new JukeboxService(hub, radio);
  hub.start();
  await settle();
  daemon.push({ case: "capabilities", value: { audioPlayback: true, radioRelay: true, ncspot: true } });
  return { daemon, hub, jukebox };
}

it("applies a jukebox push to the catalog, refreshes presets, and drops superseded catalog reads", async () => {
  const { daemon, hub, jukebox } = await fixture();
  const release = jukebox.presets.retain();
  const stale = deferred<Uint8Array>();
  daemon.answers.set("/api/jukebox", stale.promise);
  const oldRead = jukebox.catalog.refresh();
  daemon.answers.set("/api/jukebox/presets", Promise.resolve(catalog("editable")));
  // The push carries the whole catalog (`Radio.SetStations` in the mod).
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
  daemon.answers.set("/api/audio", Promise.resolve(toBinary(AudioStateSchema, create(AudioStateSchema, {
    playing: true, title: "Reconnected",
  }))));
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
  const radio = new RadioPlayback(() => {
    const decoder = new Decoder();
    decoders.push(decoder);
    return decoder as unknown as HTMLAudioElement;
  }, async (url, options) => {
    requests.push({ url: String(url), signal: options?.signal });
    return oldTitle.promise;
  }, () => `listener-${decoders.length}`);
  const { daemon, hub, jukebox } = await fixture(radio);
  jukebox.setOutput("local");
  jukebox.setVolume(0.28);
  jukebox.playStation("station", "main");
  await settle();
  expect(decoders[0]!.src).toContain("/media/radio?station=station&stream=main&listener=");
  expect(decoders[0]!.volume).toBe(0.28);
  expect(requests[0]!.url).toContain("/media/radio/title?listener=");
  expect(jukebox.playback.get().phase).toBe("playing");
  expect(daemon.sent).toEqual([]);
  jukebox.setOutput("host");
  expect(decoders[0]!.released).toBe(true);
  expect(requests[0]!.signal?.aborted).toBe(true);
  oldTitle.resolve(Response.json({ title: "Retired title" }));
  await settle();
  expect(jukebox.playback.get().title).toBe("");
  jukebox.soundtrack();
  expect(daemon.sent.at(-1)?.payload).toMatchObject({
    case: "audio", value: { change: { case: "transport", value: "ost" } },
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
  const radio = new RadioPlayback(() => {
    const decoder = new Decoder(count++ === 0 ? blocked.promise.then(() => {
      throw new DOMException("Gesture required", "NotAllowedError");
    }) : Promise.resolve());
    return decoder as unknown as HTMLAudioElement;
  }, async () => Response.json({ title: "A track" }));
  const { hub, jukebox } = await fixture(radio);
  jukebox.setOutput("local");
  jukebox.play();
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
