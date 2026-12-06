//! Command palette: fuzzy search over registered commands with
//! recent ones first, and nested, filterable levels for commands that pick a target.
//! Each level keeps its filter and selection while a deeper one is open; Escape or
//! Backspace on an empty filter goes back. Ranking lives in `workspace/paletteSearch`.

import { createMemo, createSignal, For, flush, onSettled, Show } from "solid-js";
import { type AppContext, useApp } from "../app/context";
import { readLocal, writeLocal } from "../app/services/preferences";
import { Value } from "../hub/value";
import { openSession } from "../sidebar/agents/AgentsTree";
import { type Command, type CommandChoice, shortcutLabel } from "../workspace/commands";
import { highlightRuns } from "../workspace/fuzzy";
import { loadHistory, type SearchEntry, searchCommands, searchOptions, trackHistory } from "../workspace/paletteSearch";
import { Icon } from "./kit/Icon";
import { useValue } from "./reactive";

/** A level to start in, set before opening the palette (Add…, a command's picker). */
export interface PaletteLevel {
  readonly title: string;
  readonly entries: () => CommandChoice[];
  /** The command this level belongs to, for recent-command history. */
  readonly command?: string;
}
const paletteStart = new Value<PaletteLevel | null>(null);

/** Open the palette at `level`, or move an open palette there. */
export function openPaletteAt(app: AppContext, level: PaletteLevel): void {
  paletteStart.set(level);
  app.workspace.paletteOpen.set(true);
}

/**
 * A command that picks its target in a palette level. The
 * rows are built when the level opens; `empty` is the disabled placeholder row.
 */
export function pickerCommand<T>(
  app: AppContext,
  spec: {
    id: string;
    category: string;
    title: string;
    group?: string;
    enabled?: () => boolean;
    items: () => readonly T[];
    label: (item: T) => string;
    empty: string | (() => string);
    run: (item: T) => void;
  },
): Command {
  const children = (): CommandChoice[] => {
    const rows = spec.items().map((item) => ({ label: spec.label(item), run: () => spec.run(item) }));
    return rows.length
      ? rows
      : [{ label: typeof spec.empty === "string" ? spec.empty : spec.empty(), enabled: () => false }];
  };
  return {
    id: spec.id,
    title: spec.title,
    category: spec.category,
    group: spec.group,
    enabled: spec.enabled,
    children,
    run: () => openPaletteAt(app, { title: `${spec.category}: ${spec.title}`, command: spec.id, entries: children }),
  };
}

/**
 * Recent command IDs, newest first, kept by this browser, not a synced preference.
 */
const HISTORY_KEY = "slopworld.palette.history";
/** Rows a PgUp / PgDn moves. */
const PAGE = 10;

/** Group headings follow the catalog order; other groups follow it. */
const GROUP_ORDER = [
  "Create",
  "Agent",
  "Project",
  "Navigation",
  "Task",
  "View",
  "Terminal",
  "Library",
  "Host",
  "Daemon",
  "Refresh",
  "Search",
  "Git",
  "Focus",
  "Settings",
  "Configuration",
  "Help",
  "Jukebox",
];

/** The row text: "Category: Title" unless the command names its own label. */
function commandLabel(command: Command): string {
  return command.label ?? (command.category ? `${command.category}: ${command.title}` : command.title);
}

/** The heading a command lists under without a filter. */
function commandGroup(command: Command): string {
  return command.group ?? command.category ?? "General";
}

interface Level {
  readonly prompt: string;
  readonly command?: string;
  readonly source: () => CommandChoice[];
  entries: CommandChoice[];
  /** The filter and selection this level had when a deeper one opened. */
  filter: string;
  index: number;
}

interface Row {
  readonly key: string;
  readonly label: string;
  readonly hits: readonly number[];
  readonly detail: string;
  readonly keys: string;
  readonly heading?: string;
  readonly disabled?: boolean;
  readonly checked?: boolean;
  readonly nested?: boolean;
  readonly choose: () => void;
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
  const [levels, setLevels] = createSignal<Level[]>([]);
  // The command list's own filter and selection, kept while a level is open.
  let root = { filter: "", index: 0 };
  // A level opened directly (Add…, a picker's chord) has no list behind it to return to.
  let direct = false;
  let input!: HTMLInputElement;
  let list!: HTMLUListElement;

  const history = () => loadHistory(readLocal(HISTORY_KEY), new Set(app.commands.list().map((c) => c.id)));
  const track = (id: string | undefined) => {
    const next = id ? trackHistory(history(), id) : null;
    if (next) writeLocal(HISTORY_KEY, next);
  };

  const setFilter = (text: string, at = 0) => {
    setQuery(text);
    input.value = text;
    setIndex(at);
  };
  const enter = (level: Omit<Level, "entries" | "filter" | "index">, replace = false) => {
    const current = levels().at(-1);
    if (current) {
      current.filter = query();
      current.index = index();
    } else root = { filter: query(), index: index() };
    const next: Level = { ...level, entries: level.source(), filter: "", index: 0 };
    setLevels((stack) => (replace ? [next] : [...stack, next]));
    setFilter("");
    input.focus();
  };
  const back = () => {
    direct = false;
    const stack = levels().slice(0, -1);
    setLevels(stack);
    const restored = stack.at(-1) ?? root;
    setFilter(restored.filter, restored.index);
    input.focus();
  };
  const startAt = (level: PaletteLevel) => {
    enter({ prompt: level.title, command: level.command, source: level.entries }, true);
    direct = true;
  };

  onSettled(() => {
    const start = paletteStart.get();
    paletteStart.set(null);
    if (start) startAt(start);
    input.focus();
    // Pickers list the task board as it stands; read it again on open.
    void app.services.tasks.feed.refresh().catch(() => {});
    void app.services.library.items.refresh().catch(() => {});
    const commands = app.commands.subscribe(() => setRevision((r) => r + 1));
    // A level chosen from an open palette closes and reopens it in one tick, so the
    // body stays mounted: enter the level here instead.
    const moved = paletteStart.subscribe((level) => {
      if (!level) return;
      paletteStart.set(null);
      startAt(level);
    });
    return () => {
      commands();
      moved();
    };
  });

  const close = () => {
    app.workspace.paletteOpen.set(false);
    app.workspace.requestFocus();
  };

  const levelRows = (level: Level): Row[] => {
    const choices = level.entries.filter((entry) => !entry.separator);
    const entries: SearchEntry[] = choices.map((entry) => ({
      label: entry.label,
      enabled: !entry.enabled || entry.enabled(),
    }));
    return searchOptions(entries, query().trim()).map(({ index: at, hits }) => {
      const entry = choices[at]!;
      return {
        key: `${at}:${entry.label}`,
        label: entry.label,
        hits,
        detail: entry.detail ?? "",
        keys: "",
        checked: entry.checked,
        disabled: !entries[at]!.enabled,
        nested: !!entry.children,
        choose: () => {
          if (entry.children) {
            enter({ prompt: `${level.prompt} › ${entry.label}`, command: level.command, source: entry.children });
            return;
          }
          close();
          entry.run?.();
          track(level.command);
        },
      };
    });
  };

  const commandRows = (): Row[] => {
    const commands = app.commands.list().filter((command) => !command.hidden);
    const groupRank = (command: Command) => {
      const at = GROUP_ORDER.indexOf(commandGroup(command));
      return at < 0 ? GROUP_ORDER.length : at;
    };
    const ordered = commands
      .map((command, order) => ({ command, order }))
      .sort((a, b) => groupRank(a.command) - groupRank(b.command) || a.order - b.order)
      .map(({ command }) => command);
    const entries: SearchEntry[] = ordered.map((command) => ({
      label: commandLabel(command),
      id: command.id,
      group: commandGroup(command),
      enabled: !command.enabled || command.enabled(),
    }));
    const filter = query().trim();
    const result = searchCommands(entries, filter, history());
    const rows: Row[] = result.hits.map(({ index: at, hits }, position) => {
      const command = ordered[at]!;
      return {
        key: command.id,
        label: entries[at]!.label,
        hits,
        detail: "",
        keys: command.children ? "" : app.commands.keysFor(command.id).map(shortcutLabel).join(", "),
        heading: filter ? undefined : position < result.recentCount ? "Recently" : entries[at]!.group,
        nested: !!command.children,
        choose: () => {
          if (command.children) {
            enter({ prompt: entries[at]!.label.replace(/…$/, ""), command: command.id, source: command.children });
            return;
          }
          close();
          if (app.commands.run(command.id)) track(command.id);
        },
      };
    });
    // Sessions are found by name; listing them all unfiltered would bury the commands.
    if (!filter) return rows;
    const sessionRows = sessions().flatMap((session): (Row & { score: number })[] => {
      const label = `Go to ${session.label || session.name}`;
      const match = searchOptions([{ label, enabled: true }], filter)[0];
      return match
        ? [
            {
              key: `session:${session.name}`,
              label,
              hits: match.hits,
              detail: session.runtime?.title ?? "",
              keys: "",
              score: 0,
              choose: () => {
                close();
                openSession(session.name, false);
              },
            },
          ]
        : [];
    });
    return [...rows, ...sessionRows];
  };

  const rows = createMemo<Row[]>(() => {
    revision();
    const level = levels().at(-1);
    return level ? levelRows(level) : commandRows();
  });
  const checklist = () =>
    levels()
      .at(-1)
      ?.entries.some((entry) => entry.checked !== undefined) ?? false;

  const select = (at: number) => {
    setIndex(at);
    queueMicrotask(() => list?.querySelector(".palette-item.selected")?.scrollIntoView({ block: "nearest" }));
  };
  const choose = (row: Row | undefined) => {
    if (!row || row.disabled) return;
    row.choose();
  };
  /** Space on a checklist row ticks it and stays; the rows are asked for again. */
  const toggle = () => {
    const level = levels().at(-1);
    const row = rows()[index()];
    if (!level || !row || row.disabled || row.checked === undefined) return;
    const choices = level.entries.filter((entry) => !entry.separator);
    const entry = choices.find((each, at) => `${at}:${each.label}` === row.key);
    entry?.run?.();
    track(level.command);
    const kept = index();
    level.entries = level.source();
    setLevels((stack) => [...stack]);
    // Reads return the value from before the write until it flushes.
    flush();
    setIndex(Math.min(kept, Math.max(0, rows().length - 1)));
  };

  const onKeyDown = (e: KeyboardEvent) => {
    const count = rows().length;
    switch (e.key) {
      case "Escape":
        e.preventDefault();
        if (levels().length > 1 || (levels().length && !direct)) back();
        else close();
        break;
      case "Backspace":
        if (query() || !levels().length) return;
        e.preventDefault();
        back();
        break;
      case " ":
        if (!checklist()) return;
        e.preventDefault();
        toggle();
        break;
      case "ArrowDown":
        e.preventDefault();
        if (count) select(index() >= count - 1 ? 0 : index() + 1);
        break;
      case "ArrowUp":
        e.preventDefault();
        if (count) select(index() <= 0 ? count - 1 : index() - 1);
        break;
      case "PageDown":
        e.preventDefault();
        if (count) select(Math.min(count - 1, index() + PAGE));
        break;
      case "PageUp":
        e.preventDefault();
        select(Math.max(0, index() - PAGE));
        break;
      case "Enter":
        e.preventDefault();
        choose(rows()[index()]);
        break;
    }
  };

  const prompt = () => levels().at(-1)?.prompt;
  return (
    <div class="palette-backdrop" onMouseDown={(e) => e.target === e.currentTarget && close()}>
      <div class="palette" role="dialog" aria-label="Command palette">
        <div class="palette-field">
          <Show when={prompt()}>
            <span class="palette-prompt" title={`${prompt()}:`}>
              {prompt()}:
            </span>
          </Show>
          <input
            ref={input}
            class="palette-input"
            aria-label={prompt() ? `${prompt()} filter` : "Search commands"}
            placeholder={prompt() ? "" : "Type a command or session…"}
            spellcheck={false}
            onInput={(e) => {
              setQuery(e.currentTarget.value);
              setIndex(0);
              list?.scrollTo({ top: 0 });
            }}
            onKeyDown={onKeyDown}
          />
        </div>
        <ul class="palette-list" ref={list}>
          <For each={rows()} keyed={(row) => row.key} fallback={<li class="palette-empty">No matches</li>}>
            {(row, i) => (
              <>
                <Show when={row().heading && row().heading !== rows()[i() - 1]?.heading}>
                  <li class="palette-group" role="presentation">
                    {row().heading}
                  </li>
                </Show>
                <li
                  class={["palette-item", { selected: i() === index(), disabled: row().disabled }]}
                  aria-disabled={row().disabled ? "true" : undefined}
                  onMouseEnter={() => setIndex(i())}
                  onMouseDown={(e) => {
                    e.preventDefault();
                    setIndex(i());
                    choose(row());
                  }}
                >
                  <Show when={row().checked !== undefined}>
                    <span class="palette-tick" aria-label={row().checked ? "Selected" : "Unselected"}>
                      <Show when={row().checked}>
                        <Icon slot="check" />
                      </Show>
                    </span>
                  </Show>
                  <span class="palette-title">
                    {/* Runs are rebuilt on every keystroke: reuse their nodes by position. */}
                    <For each={highlightRuns(row().label, row().hits)} keyed={false}>
                      {(run) => <>{run().hit ? <mark>{run().text}</mark> : run().text}</>}
                    </For>
                  </span>
                  <span class="palette-detail">{row().detail}</span>
                  <span class="palette-keys">{row().nested ? <Icon slot="chevron_right" /> : row().keys}</span>
                </li>
              </>
            )}
          </For>
        </ul>
      </div>
    </div>
  );
}
