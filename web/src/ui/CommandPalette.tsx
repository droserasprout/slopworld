//! Command palette: fuzzy search over registered commands and sessions.

import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../app/context";
import { openSession } from "../sidebar/agents/AgentsTab";
import { useValue } from "./reactive";

interface Entry {
  readonly id: string;
  readonly title: string;
  readonly detail: string;
  readonly keys: string;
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
  let input!: HTMLInputElement;

  onSettled(() => {
    input.focus();
    return app.commands.subscribe(() => setRevision((r) => r + 1));
  });

  const entries = createMemo<Entry[]>(() => {
    revision();
    const commands: Entry[] = app.commands
      .list()
      .filter((c) => !c.hidden && (!c.enabled || c.enabled()))
      .map((c) => ({
        id: c.id,
        title: c.category ? `${c.category}: ${c.title}` : c.title,
        detail: "",
        keys: app.commands.keysFor(c.id).join(", "),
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
    if (!entry) return;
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
        <input
          ref={input}
          class="palette-input"
          placeholder="Type a command or session…"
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
                class={["palette-item", { selected: i() === index() }]}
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
