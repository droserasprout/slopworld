//! Shared preferences and the device overlay. Pending edits rebase by key onto
//! the authoritative document so unrelated edits survive concurrent saves.

import type { Hub } from "../../hub/hub";
import { Value } from "../../hub/value";
import type { ClientPreferences } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { DaemonHttpError } from "../../transport/types";

export type Scope = "shared" | "device";
export type PreferenceLayer = Readonly<Record<string, unknown>>;
type Layers = Record<Scope, PreferenceLayer>;

export function object(value: unknown): PreferenceLayer {
  return value && typeof value === "object" && !Array.isArray(value) ? (value as PreferenceLayer) : {};
}

export function readLocal(key: string): unknown {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "null");
  } catch {
    return null;
  }
}

export function writeLocal(key: string, value: unknown): void {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // The current connection can still persist and restore these settings.
  }
}

const CACHE = "slopworld.preferences.v1";

function deviceId(): string {
  const saved = readLocal(`${CACHE}.device`);
  if (typeof saved === "string" && /^[a-zA-Z0-9_-]{1,64}$/.test(saved)) return saved;
  const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, "0")).join(
    "",
  );
  writeLocal(`${CACHE}.device`, id);
  return id;
}

export class PreferencesService {
  readonly layers: Value<Layers>;
  readonly revision = new Value<bigint | null>(null);
  readonly error = new Value<string | null>(null);
  readonly device: string;

  #accepted: Layers;
  #pending: Layers = { shared: {}, device: {} };
  #busy = false;
  #refresh = true;
  #latest = 0n;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    readonly hub: Hub,
    device = deviceId(),
  ) {
    this.device = device;
    const cached = object(readLocal(CACHE));
    this.#accepted = { shared: object(cached.shared), device: object(cached.device) };
    this.layers = new Value(this.#accepted);
    let endpoint = hub.endpointIdentity?.get();
    hub.endpointIdentity?.subscribe((next) => {
      if (endpoint !== undefined && next !== endpoint) {
        this.#pending = { shared: {}, device: {} };
        this.#accepted = { shared: {}, device: {} };
        this.#publish();
      }
      endpoint = next;
    });
    hub.onConnected(() => {
      this.#busy = false;
      this.#refresh = true;
      this.#latest = 0n;
      this.revision.set(null);
      void this.#sync();
    });
    hub.on("clientPreferencesChanged", ({ revision }) => {
      if (revision > this.#latest) this.#latest = revision;
      if (revision <= (this.revision.get() ?? -1n)) return;
      this.#refresh = true;
      void this.#sync();
    });
    if (hub.connected) void this.#sync();
  }

  set(scope: Scope, key: string, value: unknown): void {
    if (JSON.stringify(this.layers.get()[scope][key]) === JSON.stringify(value)) return;
    this.#pending = { ...this.#pending, [scope]: { ...this.#pending[scope], [key]: value } };
    this.#publish();
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => void this.#sync(), 200);
  }

  reset(scope: Scope, key: string): void {
    this.set(scope, key, undefined);
  }

  #publish(): void {
    const layer = (scope: Scope) => {
      const next = { ...this.#accepted[scope] };
      for (const [key, value] of Object.entries(this.#pending[scope])) {
        if (value === undefined) delete next[key];
        else next[key] = value;
      }
      return next;
    };
    const layers = { shared: layer("shared"), device: layer("device") };
    this.layers.set(layers);
    writeLocal(CACHE, layers);
  }

  #accept(reply: ClientPreferences): void {
    this.#accepted = {
      shared: object(JSON.parse(reply.sharedJson)),
      device: object(JSON.parse(reply.deviceJson)),
    };
    this.#publish();
    this.revision.set(reply.revision);
  }

  /** Forget pending edits that `sent` carried, keeping any made since it went out. */
  #settle(scope: Scope, sent: PreferenceLayer): void {
    this.#pending = {
      ...this.#pending,
      [scope]: Object.fromEntries(
        Object.entries(this.#pending[scope]).filter(([key, value]) => !Object.hasOwn(sent, key) || sent[key] !== value),
      ),
    };
  }

  async #sync(): Promise<void> {
    if (this.#busy || !this.hub.connected) return;
    const generation = this.hub.generation;
    const params = { device: this.device };
    const current = () => generation === this.hub.generation;
    this.#busy = true;
    let retry = true;
    try {
      if (this.#refresh) {
        this.#refresh = false;
        const reply = await this.hub.call("clientPreferences", "GET", { params });
        if (!current()) return;
        if (reply.revision < this.#latest) {
          this.#refresh = true;
          return;
        }
        this.#accept(reply);
      }
      if (this.revision.get() === null || this.revision.get()! < this.#latest) return;
      // Each layer goes alone, so a layer the daemon refuses cannot hold back the other.
      let refused: string | null = null;
      for (const scope of ["shared", "device"] as const) {
        const sent = this.#pending[scope];
        if (!Object.keys(sent).length) continue;
        const json = JSON.stringify(this.layers.get()[scope]);
        try {
          const reply = await this.hub.call("clientPreferences", "PUT", {
            params,
            body: {
              expectedRevision: this.revision.get()!,
              ...(scope === "shared" ? { sharedJson: json } : { deviceJson: json }),
            },
          });
          if (!current()) return;
          this.#settle(scope, sent);
          if (reply.revision >= this.#latest) {
            this.#refresh = false;
            this.#accept(reply);
          }
        } catch (error) {
          if (!current() || !(error instanceof DaemonHttpError && error.status === 400)) throw error;
          // The daemon refuses this layer as it stands (a document over its size limit):
          // resending it cannot succeed, so its edits go back and the user hears why.
          this.#settle(scope, sent);
          this.#publish();
          refused = `Could not save ${scope === "shared" ? "shared" : "this device's"} preferences. ${describeError(error)}`;
        }
      }
      this.error.set(refused);
    } catch (error) {
      if (!current()) return;
      if (error instanceof DaemonHttpError && error.status === 409) this.#refresh = true;
      else {
        retry = false;
        if (this.revision.get() === null) this.#refresh = true;
        this.error.set(describeError(error));
      }
    } finally {
      if (current()) {
        this.#busy = false;
        if (retry && (this.#refresh || Object.values(this.#pending).some((layer) => Object.keys(layer).length))) {
          clearTimeout(this.#timer);
          this.#timer = setTimeout(() => void this.#sync(), 200);
        }
      }
    }
  }
}
