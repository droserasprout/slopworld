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
  return value && typeof value === "object" && !Array.isArray(value) ? value as PreferenceLayer : {};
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
  const id = Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, "0")).join("");
  writeLocal(`${CACHE}.device`, id);
  return id;
}

export class PreferencesService {
  readonly layers: Value<Layers>;
  readonly canImport = new Value(false);
  readonly revision = new Value<bigint | null>(null);
  readonly error = new Value<string | null>(null);
  readonly device: string;

  #accepted: Layers;
  #pending: Layers = { shared: {}, device: {} };
  #busy = false;
  #refresh = true;
  #latest = 0n;
  #timer: ReturnType<typeof setTimeout> | undefined;

  constructor(readonly hub: Hub, device = deviceId()) {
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
      this.canImport.set(false);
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

  async importProfile(profileText?: string): Promise<void> {
    if (!this.hub.connected || !this.canImport.get()) throw new Error("The profile importer is only available before preferences are saved.");
    const generation = this.hub.generation;
    await this.hub.call("clientPreferencesImport", "POST", { body: { profileText } });
    if (this.hub.generation === generation) {
      this.#refresh = true;
      await this.#sync();
    }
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
    this.canImport.set(reply.canImportProfile);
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
      const expectedRevision = this.revision.get();
      if (expectedRevision === null || expectedRevision < this.#latest) return;
      const sent = this.#pending;
      const layers = this.layers.get();
      const sharedJson = Object.keys(sent.shared).length ? JSON.stringify(layers.shared) : undefined;
      const deviceJson = Object.keys(sent.device).length ? JSON.stringify(layers.device) : undefined;
      if (sharedJson !== undefined || deviceJson !== undefined) {
        const reply = await this.hub.call("clientPreferences", "PUT", {
          params, body: { expectedRevision, sharedJson, deviceJson },
        });
        if (!current()) return;
        for (const scope of ["shared", "device"] as const) {
          this.#pending = {
            ...this.#pending,
            [scope]: Object.fromEntries(Object.entries(this.#pending[scope]).filter(
              ([key, value]) => !Object.hasOwn(sent[scope], key) || sent[scope][key] !== value,
            )),
          };
        }
        if (reply.revision >= this.#latest) {
          this.#refresh = false;
          this.#accept(reply);
        }
      }
      this.error.set(null);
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
