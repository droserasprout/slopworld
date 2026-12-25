//! The list fields of a sandbox preset with their names, for its editor and the Library.

export const sandboxLists = [
  ["requires", "Required presets"],
  ["hide", "Hidden paths"],
  ["ro", "Read-only paths"],
  ["rw", "Writable paths"],
  ["dev", "Device binds"],
  ["private", "Private paths"],
  ["seed", "Seed paths"],
  ["shared", "Shared paths"],
  ["skip", "Excluded paths"],
  ["hideEnv", "Hidden environment variables"],
  ["env", "Re-exposed environment variables"],
] as const;
