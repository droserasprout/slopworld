//! The command palette, one box to find, create and run: it opens over the top bar's box, or
//! as a sheet on a narrow screen. The query's first character picks a scope (`paletteEntries`);
//! registered commands are searched by likeness with recent ones first, and those that pick
//! a target open nested, filterable levels.
//! Each level keeps its filter and selection while a deeper one is open; Escape or
//! Backspace on an empty filter goes back. Ranking lives in `workspace/paletteSearch`.
//! Files found by name follow the commands, where late answers move nothing above them,
//! and have a level of their own (Files: Open File…).

import { createEffect, createMemo, createSignal, For, onSettled, Show, untrack } from "solid-js";
import { type AppContext, useApp } from "../app/context";
import { FileFinder, MIN_FILE_QUERY, matchesFile } from "../app/services/fileFinder";
import { baseName, type FileTarget } from "../app/services/files";
import { readLocal, writeLocal } from "../app/services/preferences";
import { visibleAgentState } from "../app/services/sessions";
import { Value } from "../hub/value";
import { narrowScreen } from "../platform/narrow";
import type { SessionView } from "../protocol/gen/slopworld_pb";
import { FileRowActions } from "../sidebar/browse/FileRowActions";
import { keepKeyboardDown } from "../sidebar/floating";
import { openFoundFile } from "../views/files/FileMenu";
import { type Command, type CommandChoice, shortcutLabel } from "../workspace/commands";
import { highlightRuns } from "../workspace/fuzzy";
import { loadHistory, type SearchEntry, searchCommands, searchOptions, trackHistory } from "../workspace/paletteSearch";
import { SessionFace } from "./faces/SessionFace";
import { Icon, type IconSlot } from "./kit/Icon";
import {
  creationEntriesHere,
  focusedSessionEntries,
  homeEntries,
  inScope,
  type PaletteEntry,
  parseQuery,
  SCOPES,
  sessionEntries,
} from "./paletteEntries";
import { useValue } from "./reactive";

/** A level to start in, set before opening the palette (Add…, a command's picker). */
export interface PaletteLevel {
  readonly title: string;
  readonly entries: () => CommandChoice[];
  /** The command this level belongs to, for recent-command history. */
  readonly command?: string;
  /** Lists files by name in place of `entries`. */
  readonly files?: boolean;
}
/** The top bar's box, which the palette opens over. */
export const PALETTE_BOX_ID = "palette-box";
export const PALETTE_HINT = "Find, create or run…";

const paletteStart = new Value<PaletteLevel | null>(null);

/** Open the palette at `level`, or move an open palette there. */
export function openPaletteAt(app: AppContext, level: PaletteLevel): void {
  paletteStart.set(level);
  app.workspace.paletteOpen.set(true);
}

/** Close the palette and give the focused pane the keyboard back. */
export function closePalette(app: AppContext): void {
  app.workspace.paletteOpen.set(false);
  if (narrowScreen.get()) keepKeyboardDown(app);
  app.workspace.requestFocus();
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
/** Recent commands on the home. */
const RECENT_AT_HOME = 4;
/** A shorter query does not put sessions ahead of commands. */
const SESSION_QUERY = 2;
/** Files listed below the commands, and in their own level. */
const FILES_BELOW = 20;
const FILES_LISTED = 100;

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

/** A filter and the selected row in it. */
interface Place {
  readonly filter: string;
  readonly index: number;
}

interface Level {
  readonly prompt: string;
  readonly command?: string;
  readonly files?: boolean;
  readonly source: () => CommandChoice[];
  /** The rows, read from `source` when the level opens and again after a checklist tick. */
  readonly entries: readonly CommandChoice[];
  /** Where going back returns to; null for a level opened directly (Add…, a picker's chord). */
  readonly below: Place | null;
}

interface Row {
  readonly key: string;
  readonly label: string;
  readonly hits: readonly number[];
  readonly detail: string;
  readonly icon?: IconSlot;
  readonly session?: SessionView;
  readonly tip?: string;
  readonly keys: string;
  readonly heading?: string;
  readonly disabled?: boolean;
  readonly checked?: boolean;
  readonly nested?: boolean;
  readonly choose: () => void;
  /** A found file, with hover buttons; `leave` closes the palette ahead of one. */
  readonly file?: { readonly target: FileTarget; readonly leave: () => void };
  /** Space on a checklist row: tick it and stay. */
  readonly toggle?: () => void;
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
  const listedTitles = useValue(app.hub.listedTitles);
  const tree = useValue(app.sidebar.agentTree);
  const narrow = useValue(narrowScreen);
  const [query, setQuery] = createSignal("");
  const [index, setIndex] = createSignal(0);
  const [revision, setRevision] = createSignal(0);
  const [levels, setLevels] = createSignal<readonly Level[]>([]);
  const { files, projects } = app.services;
  const finder = new FileFinder(app.hub, projects, () => files.listingOptions.get().hidden);
  const found = useValue(finder.found);
  const findErrors = useValue(finder.errors);
  const finding = useValue(finder.busy);
  let input!: HTMLInputElement;
  let list!: HTMLUListElement;
  let dialog!: HTMLDivElement;
  // On a touchscreen the field waits for a tap: the keyboard would cover the list.
  const touch = narrowScreen.get() && typeof matchMedia === "function" && matchMedia("(pointer: coarse)").matches;
  const focusField = () => {
    if (!touch) input.focus();
    else if (!dialog.contains(document.activeElement)) dialog.focus();
  };
  const box = document.getElementById(PALETTE_BOX_ID)?.getBoundingClientRect();
  /** Centred on the box; without one on show, under the top of the window. */
  const over = box?.width ? { "--box-x": `${box.left + box.width / 2}px`, "--box-y": `${box.top}px` } : {};

  /** The scope and filter of the root level; a nested level filters by its whole query. */
  const asked = createMemo(() => parseQuery(query()));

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
  /** Open a level over what is shown, or `direct`ly in place of every level. */
  const enter = (level: Pick<Level, "prompt" | "command" | "files" | "source">, direct = false) => {
    const next: Level = {
      ...level,
      entries: level.source(),
      below: direct ? null : { filter: query(), index: index() },
    };
    setLevels((stack) => (direct ? [next] : [...stack, next]));
    setFilter("");
    focusField();
  };
  const back = () => {
    const restored = levels().at(-1)?.below ?? { filter: "", index: 0 };
    setLevels((stack) => stack.slice(0, -1));
    setFilter(restored.filter, restored.index);
    focusField();
  };
  const startAt = (level: PaletteLevel) =>
    enter({ prompt: level.title, command: level.command, files: level.files, source: level.entries }, true);

  onSettled(() => {
    const start = paletteStart.get();
    paletteStart.set(null);
    if (start) startAt(start);
    focusField();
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
    // Late files keep the row the user moved to selected.
    const release = finder.retain();
    const placed = finder.found.subscribe(() => {
      const key = untrack(() => (index() ? rows()[index()]?.key : undefined));
      if (!key) return;
      queueMicrotask(() => {
        const at = rows().findIndex((row) => row.key === key);
        setIndex((kept) => (at >= 0 ? at : Math.min(kept, Math.max(0, rows().length - 1))));
      });
    });
    return () => {
      commands();
      moved();
      placed();
      release();
    };
  });

  const close = () => closePalette(app);

  const fileRows = (limit: number): Row[] => {
    const filter = levels().length ? query().trim() : asked().filter;
    if (filter.length < MIN_FILE_QUERY) return [];
    const list: Row[] = [];
    for (const target of found()) {
      if (list.length >= limit) break;
      const hits = matchesFile(target.path, filter);
      if (!hits) continue;
      const name = baseName(target.path);
      const folder = target.path.slice(0, -name.length - 1);
      const leave = () => {
        const level = levels().at(-1);
        close();
        track(level?.command);
      };
      list.push({
        key: `file:${target.scope.key}:${target.path}`,
        label: name,
        hits,
        // The checkout comes first: a long folder is cut off at its end.
        detail: folder ? `${target.scope.label} · ${folder}` : target.scope.label,
        tip: `${target.scope.label}\n${target.path}`,
        keys: "",
        file: { target, leave },
        choose: () => {
          leave();
          openFoundFile(app, target);
        },
      });
    }
    return list;
  };
  const fileLevelRows = (): Row[] => [
    ...fileRows(FILES_LISTED),
    ...findErrors().map((error) => ({
      key: `error:${error}`,
      label: error,
      hits: [],
      detail: "",
      keys: "",
      disabled: true,
      choose: () => {},
    })),
  ];
  /** Why the list is empty. */
  const emptyText = () => {
    const level = levels().at(-1);
    if (level && !level.files) return "No matches";
    if (!level && !["all", "files"].includes(asked().scope.id)) return "No matches";
    if (finding()) return "Searching files…";
    if (!level && asked().scope.id === "all") return "No matches";
    if (!app.hub.connected) return "Waiting for the daemon connection.";
    if (!finder.supported()) return "This daemon cannot find files by name. Update it first.";
    if (!projects.selected.get().length) return projects.emptyReason();
    return (level ? query().trim() : asked().filter).length < MIN_FILE_QUERY
      ? "Type part of a file name."
      : "No matches";
  };
  createEffect(
    () => {
      const level = levels().at(-1);
      if (level) return level.files ? query().trim() : "";
      const { scope, filter } = asked();
      return scope.id === "all" || scope.id === "files" ? filter : "";
    },
    (text) => finder.ask(text),
  );

  const levelRows = (level: Level): Row[] => {
    if (level.files) return fileLevelRows();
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
        toggle:
          entry.checked === undefined
            ? undefined
            : () => {
                entry.run?.();
                track(level.command);
                reread(level);
              },
      };
    });
  };
  /** Ask a checklist level for its rows again, keeping the selection on the same line. */
  const reread = (level: Level) => {
    const next: Level = { ...level, entries: level.source() };
    setLevels((stack) => stack.map((each) => (each === level ? next : each)));
    setIndex((kept) => Math.min(kept, Math.max(0, levelRows(next).length - 1)));
  };

  const commandRows = (filter: string): { rows: Row[]; recent: number } => {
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
    return { rows, recent: result.recentCount };
  };

  /**
   * Entries as rows: all under their headings, or without them those like the filter, best
   * first. Sessions are found by a part of their label or title too, after the names.
   */
  const entryRows = (entries: readonly PaletteEntry[], filter: string): Row[] => {
    const named = searchOptions(
      entries.map(({ label, enabled }) => ({ label, enabled: !enabled || enabled() })),
      filter,
    );
    const listed = new Set(named.map(({ index: at }) => at));
    const lower = filter.toLowerCase();
    const titled = entries.flatMap(({ key, detail }, at) =>
      key.startsWith("session:") && !listed.has(at) && detail?.toLowerCase().includes(lower)
        ? [{ index: at, hits: [] }]
        : [],
    );
    return [...named, ...titled].map(({ index: at, hits }) => {
      const entry = entries[at]!;
      return {
        key: entry.key,
        label: entry.label,
        hits,
        detail: entry.detail ?? "",
        icon: entry.icon,
        session: entry.session,
        keys: entry.command ? app.commands.keysFor(entry.command).map(shortcutLabel).join(", ") : "",
        heading: filter ? undefined : entry.group,
        disabled: !!entry.enabled && !entry.enabled(),
        nested: !!entry.children,
        choose: () => {
          if (entry.children) enter({ prompt: entry.label, source: entry.children });
          else {
            close();
            entry.run?.();
          }
        },
      };
    });
  };

  const allRows = (filter: string): Row[] => {
    const commands = commandRows(filter);
    if (!filter) {
      const { first, last } = homeEntries(app, narrow());
      const recent = commands.rows.slice(0, Math.min(commands.recent, RECENT_AT_HOME));
      return [...entryRows(first, ""), ...recent, ...entryRows(last, "")];
    }
    // A session whose name the query starts goes first; other likenesses stay under the commands.
    const lower = filter.toLowerCase();
    const found = entryRows(sessionEntries(app), filter);
    const named = (row: Row) => filter.length >= SESSION_QUERY && row.label.toLowerCase().startsWith(lower);
    return [
      ...found.filter(named),
      ...commands.rows,
      ...entryRows([...focusedSessionEntries(app), ...creationEntriesHere(app, true)], filter),
      ...found.filter((row) => !named(row)),
      ...fileRows(FILES_BELOW).map((row) => ({ ...row, heading: "Files" })),
    ];
  };

  const rootRows = (): Row[] => {
    // What the entries read outside signals.
    sessions();
    listedTitles();
    tree();
    const { scope, filter } = asked();
    switch (scope.id) {
      case "agents":
        return entryRows(sessionEntries(app), filter);
      case "new":
        return entryRows(creationEntriesHere(app, !!filter), filter);
      case "commands":
        return commandRows(filter).rows;
      case "files":
        return fileLevelRows();
      default:
        return allRows(filter);
    }
  };

  const rows = createMemo<Row[]>(() => {
    revision();
    const level = levels().at(-1);
    return level ? levelRows(level) : rootRows();
  });
  /** Rows are aligned past a mark where any of them has one. */
  const marked = () => rows().some(({ icon, session }) => icon || session);
  const checklist = () =>
    levels()
      .at(-1)
      ?.entries.some((entry) => entry.checked !== undefined) ?? false;

  const select = (at: number) => {
    setIndex(at);
    queueMicrotask(() => list?.querySelector(".palette-item.selected")?.scrollIntoView({ block: "nearest" }));
  };
  // Rows drawn under a mouse at rest get its events too; only a moved one selects.
  let pointer: { x: number; y: number } | undefined;
  const pointerMoved = ({ clientX: x, clientY: y }: MouseEvent) => {
    const moved = !!pointer && (pointer.x !== x || pointer.y !== y);
    pointer = { x, y };
    return moved;
  };
  const choose = (row: Row | undefined) => {
    if (!row || row.disabled) return;
    row.choose();
  };
  const toggle = () => {
    const row = rows()[index()];
    if (row && !row.disabled) row.toggle?.();
  };

  const onKeyDown = (e: KeyboardEvent) => {
    const count = rows().length;
    switch (e.key) {
      case "Escape":
        e.preventDefault();
        if (levels().at(-1)?.below) back();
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
      <div
        class="palette"
        role="dialog"
        aria-label="Command palette"
        tabindex="-1"
        ref={dialog}
        style={over}
        // Until the field is tapped on a touchscreen, a keyboard's keys land here.
        onKeyDown={(e) => e.target === e.currentTarget && onKeyDown(e)}
      >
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
            placeholder={prompt() ? "" : PALETTE_HINT}
            spellcheck={false}
            onInput={(e) => {
              setQuery(e.currentTarget.value);
              setIndex(0);
              list?.scrollTo({ top: 0 });
            }}
            onKeyDown={onKeyDown}
          />
        </div>
        <Show when={!prompt()}>
          <div class="palette-scopes" role="group" aria-label="Search in">
            <For each={SCOPES}>
              {(scope) => (
                <button
                  type="button"
                  class={["palette-scope", { active: asked().scope === scope }]}
                  aria-pressed={asked().scope === scope ? "true" : "false"}
                  title={scope.prefix ? `Or type ${scope.prefix} first` : undefined}
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => {
                    setFilter(inScope(query(), scope));
                    focusField();
                  }}
                >
                  <Show when={scope.prefix}>
                    <b aria-hidden="true">{scope.prefix}</b>
                  </Show>
                  {scope.label}
                </button>
              )}
            </For>
          </div>
        </Show>
        <ul class={["palette-list", { marked: marked() }]} ref={list}>
          <For each={rows()} keyed={(row) => row.key} fallback={<li class="palette-empty">{emptyText()}</li>}>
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
                  title={row().tip}
                  onMouseMove={(e) => pointerMoved(e) && setIndex(i())}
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
                  <Show when={marked()}>
                    <span class="palette-mark" aria-hidden="true">
                      <Show
                        when={row().session}
                        fallback={<Show when={row().icon}>{(icon) => <Icon slot={icon()} />}</Show>}
                      >
                        {(session) => (
                          <span class={["tree-badge", visibleAgentState(session())]}>
                            <SessionFace session={session()} />
                          </span>
                        )}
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
                  <Show when={row().file}>
                    {(file) => (
                      // The row opens on mouse down, and the filter keeps the focus.
                      <span
                        class="palette-actions"
                        onMouseDown={(e) => {
                          e.preventDefault();
                          e.stopPropagation();
                        }}
                      >
                        <FileRowActions target={file().target} before={() => file().leave()} />
                      </span>
                    )}
                  </Show>
                </li>
              </>
            )}
          </For>
        </ul>
      </div>
    </div>
  );
}
