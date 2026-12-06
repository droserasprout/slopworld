import { describe, expect, it } from "vitest";
import { workspaceCommands } from "../src/app/commands";
import type { AppContext } from "../src/app/context";

/** Any property is another stub, calls return stubs, and iteration yields nothing. */
function stub(): unknown {
  const target = () => undefined;
  const proxy: unknown = new Proxy(target, {
    get: (_, property) => {
      if (property === Symbol.iterator) return function* () {};
      if (property === Symbol.toPrimitive) return () => "";
      if (property === "then") return undefined;
      return proxy;
    },
    apply: () => proxy,
  });
  return proxy;
}

/**
 * Default global chords stay out of the terminal's way (web/README.md). Plain
 * letters belong to the selected agent, which only the focused tree handles.
 */
function allowed(chord: string, category: string | undefined): boolean {
  if (chord === "Ctrl+`" || chord === "Shift+/") return true;
  if (/^F([1-9]|1[0-2])$/.test(chord)) return true;
  if (/^Alt\+Shift\+./.test(chord)) return true;
  if (/^Alt\+[A-Z0-9]$/.test(chord)) return true;
  return category === "Agent" && /^([A-Z]|Delete)$/.test(chord);
}

describe("default chords", () => {
  it("come only from families that leave the terminal its keys", () => {
    const commands = workspaceCommands(stub() as AppContext);
    const offenders = commands.flatMap((command) =>
      (command.keys ?? [])
        .filter((chord) => !allowed(chord, command.category))
        .map((chord) => `${command.id}: ${chord}`),
    );
    expect(commands.length).toBeGreaterThan(20);
    expect(offenders).toEqual([]);
  });
});
