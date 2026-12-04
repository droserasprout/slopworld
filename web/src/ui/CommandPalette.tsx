//! Command palette: fuzzy search over registered commands and sessions, plus the
//! nested, filterable Add… levels from the creation tree.

import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../app/context";
import { creationEntries, type CreationEntry } from "../app/creation";
import { Value } from "../hub/value";
import { openSession } from "../sidebar/agents/AgentsTree";
import { useValue } from "./reactive";
import { shortcutLabel } from "../workspace/commands";

/** Set before opening the palette to start in the Add… levels. */
export const paletteAddMode = new Value(false);

interface Entry {
  readonly id: string;
  readonly title: string;
  readonly detail: string;
  readonly keys: string;
  readonly disabled?: boolean;
  /** Choosing descends into these entries instead of running. */
  readonly children?: () => CreationEntry[];
  run(): void;
}

/** Subsequence match score; lower is better, null when not a match. */
export function fuzzyScore(query: string, text: string): number | null {
  if (!query) return 0;
  const q = query.toLowerCase();
  const t = text.toLowerCase();
  const direct = t.indexOf(q);
  if (direct >= 0) return direct;
  let score = 100;
  let at = 0;
  for (const ch of q) {
    const found = t.indexOf(ch, at);
    if (found < 0) return null;
    score += found - at;
    at = found + 1;
  }
  return score;
}

export function CommandPalette() {
  const app = useApp();
  const open = useValue(app.workspace.paletteOpen);
  return (
    <Show when={open()}>
      <PaletteBody />
    </Show>
  );
}

function PaletteBody() {
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  const [query, setQuery] = createSignal("");
  const [index, setIndex] = createSignal(0);
  const [revision, setRevision] = createSignal(0);
  // Add… levels: each entry is the list shown at that depth, with its title.
  const [levels, setLevels] = createSignal<{ title: string; entries: CreationEntry[] }[]>(
    paletteAddMode.get() ? [{ title: "Add", entries: creationEntries(app) }] : []);
  paletteAddMode.set(false);
  let input!: HTMLInputElement;

  onSettled(() => {
    input.focus();
    const commands = app.commands.subscribe(() => setRevision((r) => r + 1));
    // Add… chosen from an open palette closes and reopens it in one tick, so the body
    // stays mounted: enter the Add level here instead.
    const addMode = paletteAddMode.subscribe((on) => {
      if (!on) return;
      paletteAddMode.set(false);
      setLevels([{ title: "Add", entries: creationEntries(app) }]);
      setQuery("");
      input.value = "";
      setIndex(0);
      input.focus();
    });
    return () => { commands(); addMode(); };
  });

  const level = () => levels().at(-1);
  const levelEntries = (list: readonly CreationEntry[]): Entry[] => list.filter((entry) => !entry.separator).map((entry, i) => ({
    id: `add:${i}:${entry.label}`,
    title: entry.label,
    detail: entry.detail ?? "",
    keys: entry.children ? "▸" : "",
    disabled: entry.enabled ? !entry.enabled() : false,
    children: entry.children,
    run: () => entry.run?.(),
  }));

  const entries = createMemo<Entry[]>(() => {
    revision();
    const nested = level();
    if (nested) {
      const q = query().trim();
      return levelEntries(nested.entries)
        .map((e) => ({ e, score: fuzzyScore(q, `${e.title} ${e.detail}`) }))
        .filter((x): x is { e: Entry; score: number } => x.score !== null)
        .sort((a, b) => a.score - b.score)
        .map((x) => x.e);
    }
    const commands: Entry[] = app.commands
      .list()
      .filter((c) => !c.hidden && (!c.enabled || c.enabled()))
      .map((c) => ({
        id: c.id,
        title: c.category ? `${c.category}: ${c.title}` : c.title,
        detail: "",
        keys: app.commands.keysFor(c.id).map(shortcutLabel).join(", "),
        run: () => app.commands.run(c.id),
      }));
    const sessionEntries: Entry[] = sessions().map((s) => ({
      id: `session:${s.name}`,
      title: `Go to ${s.label || s.name}`,
      detail: s.runtime?.title ?? "",
      keys: "",
      run: () => openSession(s.name, false),
    }));
    const q = query().trim();
    return [...sessionEntries, ...commands]
      .map((e) => ({ e, score: fuzzyScore(q, `${e.title} ${e.detail}`) }))
      .filter((x): x is { e: Entry; score: number } => x.score !== null)
      .sort((a, b) => a.score - b.score)
      .slice(0, 50)
      .map((x) => x.e);
  });

  const close = () => {
    app.workspace.paletteOpen.set(false);
    app.workspace.requestFocus();
  };
  const choose = (entry: Entry | undefined) => {
    if (!entry || entry.disabled) return;
    if (entry.children) {
      setLevels((list) => [...list, { title: entry.title, entries: entry.children!() }]);
      setQuery("");
      input.value = "";
      setIndex(0);
      return;
    }
    close();
    entry.run();
  };

  const onKeyDown = (e: KeyboardEvent) => {
    const list = entries();
    switch (e.key) {
      case "Escape":
        e.preventDefault();
        close();
        break;
      case "Backspace":
        if (query() || !levels().length) return;
        e.preventDefault();
        setLevels((list) => list.slice(0, -1));
        setIndex(0);
        break;
      case "ArrowDown":
        e.preventDefault();
        setIndex((i) => Math.min(list.length - 1, i + 1));
        break;
      case "ArrowUp":
        e.preventDefault();
        setIndex((i) => Math.max(0, i - 1));
        break;
      case "Enter":
        e.preventDefault();
        choose(list[index()]);
        break;
    }
  };

  return (
    <div class="palette-backdrop" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div class="palette" role="dialog" aria-label="Command palette">
        <Show when={levels().length}>
          <div class="palette-crumbs">{levels().map(({ title }) => title).join(" › ")} <span>(Backspace goes up)</span></div>
        </Show>
        <input
          ref={input}
          class="palette-input"
          placeholder={levels().length ? "Filter…" : "Type a command or session…"}
          spellcheck={false}
          onInput={(e) => {
            setQuery(e.currentTarget.value);
            setIndex(0);
          }}
          onKeyDown={onKeyDown}
        />
        <ul class="palette-list">
          <For each={entries()} keyed={(e) => e.id} fallback={<li class="palette-empty">No matches</li>}>
            {(entry, i) => (
              <li
                class={["palette-item", { selected: i() === index(), disabled: entry().disabled }]}
                onMouseEnter={() => setIndex(i())}
                onMouseDown={(e) => {
                  e.preventDefault();
                  choose(entry());
                }}>
                <span class="palette-title">{entry().title}</span>
                <span class="palette-detail">{entry().detail}</span>
                <span class="palette-keys">{entry().keys}</span>
              </li>
            )}
          </For>
        </ul>
      </div>
    </div>
  );
}
