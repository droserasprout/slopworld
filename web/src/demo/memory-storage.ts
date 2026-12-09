//! The demo keeps what the client would save (layout, preferences, a device id, player
//! settings) in memory. Every frame on the landing page shares one origin: saved there, a
//! visitor's changes in one frame would reach the others and outlive the Replay button, and
//! the page would leave an id behind in the visitor's browser. Imported first, before any
//! client module can reach for storage.

const items = new Map<string, string>();

const memory: Storage = {
  get length() {
    return items.size;
  },
  clear: () => items.clear(),
  getItem: (key) => items.get(key) ?? null,
  key: (index) => [...items.keys()][index] ?? null,
  removeItem: (key) => {
    items.delete(key);
  },
  setItem: (key, value) => {
    items.set(key, String(value));
  },
};

Object.defineProperty(globalThis, "localStorage", { configurable: true, value: memory });
