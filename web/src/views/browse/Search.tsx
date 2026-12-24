//! Search in the Code screen: a query, its options while in use, and
//! results in place of the checkouts, grouped project › checkout › file › match. The daemon runs ripgrep.

import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { type AppContext, currentApp, useApp } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import type { SearchDraft, SearchGroup } from "../../app/services/search";
import { writeClipboard } from "../../platform/clipboard";
import type { SearchMatch } from "../../protocol/gen/slopworld_pb";
import { HeadingRow, NoteRow, type RowAct, RowActions } from "../../sidebar/browse/BrowseRows";
import { keyboardRows } from "../../sidebar/browse/keyboardRows";
import { fail } from "../../ui/kit/failure";
import { type MenuItem, openMenu } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { editInEditor, fileActionItems } from "../files/FileMenu";
import { openCodeFile } from "../readers/codePanes";
import { searching } from "./codeScreen";
import "./search.css";
import { Icon } from "../../ui/kit/Icon";

/** Every project, checkout and file fold of the current results. */
function resultKeys(): string[] {
  const groups = currentApp().services.search.results.value.get() ?? [];
  return [
    ...new Set(
      groups.flatMap((group) => [
        projectKey(group),
        group.scope.key,
        ...byFile(group.matches).map(([path]) => fileKey(group, path)),
      ]),
    ),
  ];
}

export const searchFolds = {
  allFolded: () => {
    const keys = resultKeys();
    return keys.length > 0 && keys.every((key) => currentApp().services.search.folds.isCollapsed(key));
  },
  setAll: (folded: boolean) => currentApp().services.search.folds.setAll(resultKeys(), folded),
};

type Option = "case" | "word" | "regex" | "ignored" | "useInclude" | "useExclude";
const OPTIONS: readonly { key: Option; label: string; tip: string }[] = [
  { key: "case", label: "case", tip: "Case-sensitive search" },
  { key: "word", label: "word", tip: "Match whole words" },
  { key: "regex", label: "regex", tip: "Interpret the query as a regex" },
  { key: "ignored", label: "gitignd", tip: "Include files ignored by Git" },
  { key: "useInclude", label: "inc", tip: "Filter included paths by glob" },
  { key: "useExclude", label: "exc", tip: "Filter excluded paths by glob" },
];
const PATH_TIP = "Path or glob, e.g. notes, *.cs, src/**, or *.{cs,rs}";
const INDENT = 11;

/** The query field. Results show once a query is submitted; clearing it brings the checkouts back. */
export function SearchForm() {
  const app = useApp();
  const { library, search } = app.services;
  const draft = useValue(search.draft);
  let query!: HTMLInputElement;
  const active = useValue(searching);
  onSettled(() => library.items.retain());
  // Closing the screen stops a search in flight; reopening it runs that search again.
  onSettled(() => search.retain());

  /** Option toggles apply the current draft, query text included. */
  const toggle = (key: Option) => {
    search.update({ [key]: !search.draft.get()[key] });
    if (search.draft.get().q) search.submit();
  };
  const seed = (key: keyof Pick<SearchDraft, "q" | "include" | "exclude">) => (element: HTMLInputElement) => {
    element.value = search.draft.get()[key];
  };

  return (
    <form
      class={["search-form", { active: active() }]}
      role="search"
      onSubmit={(event) => {
        event.preventDefault();
        query.blur();
        search.submit();
        searching.set(!!search.draft.get().q);
      }}
    >
      <div class="search-query">
        <input
          ref={(element) => {
            query = element;
            seed("q")(element);
          }}
          class="input"
          type="search"
          aria-label="Search files"
          placeholder="Search files"
          data-screen-search=""
          spellcheck={false}
          onInput={(event) => {
            search.update({ q: event.currentTarget.value });
            if (!event.currentTarget.value) searching.set(false);
          }}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              searching.set(false);
              event.currentTarget.blur();
            }
          }}
        />
        <button type="submit" class="btn primary" title="Search">
          ›
        </button>
      </div>
      <div class="search-options">
        <For each={OPTIONS}>
          {(option) => (
            <button
              type="button"
              class={["search-option", { on: draft()[option.key] }]}
              title={option.tip}
              aria-pressed={draft()[option.key] ? "true" : "false"}
              onClick={() => toggle(option.key)}
            >
              {option.label}
            </button>
          )}
        </For>
      </div>
      <Show when={draft().useInclude}>
        <label class="search-path" title={PATH_TIP}>
          <input
            class="input mono"
            ref={seed("include")}
            onInput={(event) => search.update({ include: event.currentTarget.value })}
          />
          <span>inc</span>
        </label>
      </Show>
      <Show when={draft().useExclude}>
        <label class="search-path" title={PATH_TIP}>
          <input
            class="input mono"
            ref={seed("exclude")}
            onInput={(event) => search.update({ exclude: event.currentTarget.value })}
          />
          <span>exc</span>
        </label>
      </Show>
    </form>
  );
}

function hasResults(group: SearchGroup): boolean {
  return group.matches.length > 0 || !!group.error || !!group.truncated;
}

const fileKey = (group: SearchGroup, path: string) => `${group.scope.key}\n${path}`;
const projectKey = (group: SearchGroup) => `project:${group.scope.projectId}`;

function byFile(matches: readonly SearchMatch[]): [string, SearchMatch[]][] {
  const files = new Map<string, SearchMatch[]>();
  for (const match of matches) {
    const list = files.get(match.path);
    if (list) list.push(match);
    else files.set(match.path, [match]);
  }
  return [...files];
}

/**
 * Matches a checkout lists before its "Show N more matches" row. Every match is a mounted row, and a common word
 * across a dozen worktrees finds thousands.
 */
const FIRST_MATCHES = 100;

interface FileResult {
  readonly path: string;
  /** All matches in the file; `matches` holds the listed ones. */
  readonly total: number;
  readonly matches: SearchMatch[];
}

/** The files of the first `limit` matches. */
function listedFiles(matches: readonly SearchMatch[], limit: number): FileResult[] {
  const files: FileResult[] = [];
  let left = limit;
  for (const [path, all] of byFile(matches)) {
    if (left <= 0) break;
    files.push({ path, total: all.length, matches: all.slice(0, left) });
    left -= all.length;
  }
  return files;
}

/** The result hierarchy. */
export function SearchResults() {
  const {
    services: { search },
  } = useApp();
  const groups = useValue(search.results.value);
  const loading = useValue(search.results.loading);
  const submitted = useValue(search.submitted);
  const folds = useValue(search.folds.collapsed);
  const list = () => groups() ?? [];
  const projects = () => {
    const byProject = new Map<string, SearchGroup[]>();
    for (const group of list()) {
      const key = projectKey(group);
      const entry = byProject.get(key);
      if (entry) entry.push(group);
      else byProject.set(key, [group]);
    }
    return [...byProject].filter(([, entries]) => loading() || entries.some(hasResults));
  };
  const note = () =>
    list().length === 0 || (!loading() && !list().some(hasResults))
      ? loading()
        ? "Searching"
        : !submitted()?.q.trim()
          ? "Type a query and press Enter."
          : "No results."
      : undefined;

  return (
    <div class="browse-tree" role="tree" aria-label="Search results" ref={keyboardRows}>
      <Show when={note()}>
        <NoteRow>{note()}</NoteRow>
      </Show>
      <For each={projects()} keyed={([key]) => key}>
        {(project) => {
          // The row stays while its checkouts' results arrive: read them where they render.
          const key = () => project()[0];
          const entries = () => project()[1];
          const first = () => entries()[0]!;
          // Every submitted checkout counts, so result arrival can't change the heading policy.
          const merged = () => entries().length === 1 && first().scope.worktree === "main";
          return (
            <>
              <HeadingRow
                label={first().scope.project}
                depth={0}
                collapsed={folds().has(key())}
                mainCheckout={merged()}
                tooltip={
                  merged()
                    ? `${first().scope.project}\n${first().matches.length} matching lines`
                    : first().scope.project
                }
                tail={merged() ? <span class="browse-figure dim">{first().matches.length}</span> : undefined}
                onToggle={() => search.folds.toggle(key())}
              />
              <Show when={!folds().has(key())}>
                <For each={entries().filter((group) => loading() || hasResults(group))}>
                  {(group) => <Checkout group={group} merged={merged()} />}
                </For>
              </Show>
            </>
          );
        }}
      </For>
      <Show when={loading() && list().length > 0}>
        <NoteRow>Searching</NoteRow>
      </Show>
    </div>
  );
}

function Checkout(props: { group: SearchGroup; merged: boolean }) {
  const {
    services: { search },
  } = useApp();
  const folds = useValue(search.folds.collapsed);
  const main = () => props.group.scope.worktree === "main";
  const label = () => (main() ? "main" : props.group.scope.name);
  const base = () => (props.merged ? 1 : 2);
  const [all, setAll] = createSignal(false);
  const files = createMemo(() => listedFiles(props.group.matches, all() ? Infinity : FIRST_MATCHES));
  const unlisted = () => (all() ? 0 : Math.max(0, props.group.matches.length - FIRST_MATCHES));
  return (
    <>
      <Show when={!props.merged}>
        <HeadingRow
          label={label()}
          depth={1}
          collapsed={folds().has(props.group.scope.key)}
          mainCheckout={main()}
          tooltip={`${label()}\n${props.group.matches.length} matching lines`}
          tail={<span class="browse-figure dim">{props.group.matches.length}</span>}
          onToggle={() => search.folds.toggle(props.group.scope.key)}
        />
      </Show>
      <Show when={props.merged || !folds().has(props.group.scope.key)}>
        <Show
          when={props.group.error}
          fallback={
            <For each={files()} keyed={(file) => file.path}>
              {(file) => <FileMatches group={props.group} file={file()} depth={base()} />}
            </For>
          }
        >
          <NoteRow depth={base()} tone="danger">
            {props.group.error}
          </NoteRow>
        </Show>
        <Show when={unlisted()}>
          <MoreRow count={unlisted()} depth={base()} onShow={() => setAll(true)} />
        </Show>
        <Show when={props.group.truncated}>
          <NoteRow depth={base()}>More matches are not listed.</NoteRow>
        </Show>
      </Show>
    </>
  );
}

/** Lists the rest of a checkout's matches. The keyboard's place passes to the first of them. */
function MoreRow(props: { count: number; depth: number; onShow: () => void }) {
  return (
    <div
      class="browse-row search-more"
      role="treeitem"
      tabindex="-1"
      aria-level={props.depth + 1}
      style={{ "padding-inline-start": `calc(var(--space-2) + ${props.depth * INDENT}px)` }}
      onClick={() => props.onShow()}
    >
      <span class="browse-chevron" aria-hidden="true" />
      <span class="browse-label">{`Show ${props.count} more ${props.count === 1 ? "match" : "matches"}`}</span>
    </div>
  );
}

function FileMatches(props: { group: SearchGroup; file: FileResult; depth: number }) {
  const app = useApp();
  const search = app.services.search;
  const folds = useValue(search.folds.collapsed);
  const key = () => fileKey(props.group, props.file.path);
  const target = (): FileTarget => ({ scope: props.group.scope, path: props.file.path });
  return (
    <>
      <div
        class="browse-row directory"
        role="treeitem"
        tabindex="-1"
        aria-level={props.depth + 1}
        aria-expanded={folds().has(key()) ? "false" : "true"}
        style={{ "padding-inline-start": `calc(var(--space-2) + ${props.depth * INDENT}px)` }}
        title={`${props.file.path}\n${props.file.total} matching lines\n\nClick to ${folds().has(key()) ? "unfold" : "fold"}.`}
        onClick={() => search.folds.toggle(key())}
        onContextMenu={(event) => {
          event.preventDefault();
          openMenu(event.clientX, event.clientY, matchMenu(app, target(), props.file.matches[0]!));
        }}
      >
        <span class="browse-chevron" aria-hidden="true">
          <Icon slot={folds().has(key()) ? "chevron_right" : "chevron_down"} />
        </span>
        <span class="browse-label">{props.file.path}</span>
        <span class="browse-tail">
          <span class="browse-figure dim">{props.file.total}</span>
        </span>
      </div>
      <Show when={!folds().has(key())}>
        <For each={props.file.matches}>
          {(match) => <MatchRow target={target()} match={match} depth={props.depth + 1} />}
        </For>
      </Show>
    </>
  );
}

function MatchRow(props: { target: FileTarget; match: SearchMatch; depth: number }) {
  const app = useApp();
  const line = () => Number(props.match.line);
  const act = (action: RowAct) =>
    action === "edit" ? editInEditor(app, props.target, line()) : open(app, props.target, line());
  return (
    <div
      class="browse-row search-match"
      role="treeitem"
      tabindex="-1"
      aria-level={props.depth + 1}
      style={{ "padding-inline-start": `calc(var(--space-2) + ${props.depth * INDENT}px)` }}
      title={`${props.match.path}:${props.match.line}:${props.match.column}\n${props.match.text.trim()}`}
      onClick={() => open(app, props.target, line())}
      onDblClick={() => open(app, props.target, line(), true)}
      onContextMenu={(event) => {
        event.preventDefault();
        openMenu(event.clientX, event.clientY, matchMenu(app, props.target, props.match));
      }}
    >
      <span class="search-at">{`${props.match.line}:${props.match.column}`}</span>
      <span class="browse-label search-text">{props.match.text.trim()}</span>
      <span class="browse-hover">
        <RowActions acts={["view", "edit"]} run={act} />
      </span>
    </div>
  );
}

/** The file at the match's line; an open search reader jumps instead. */
function open(app: AppContext, target: FileTarget, line: number, pinned = false): void {
  openCodeFile(app, target, "view", line, "search", pinned);
}

/** A match or file row's menu. */
function matchMenu(app: AppContext, target: FileTarget, match: SearchMatch): MenuItem[] {
  const absolute = `${target.scope.root.replace(/\/+$/, "")}/${match.path}`;
  const copy = (text: string) => () =>
    void writeClipboard(app.hub.transport.kind, "clipboard", text).catch((error: unknown) =>
      fail("Copy failed", error),
    );
  const line = Number(match.line);
  return [
    { label: "Copy path", run: copy(absolute) },
    { label: "Copy relative path", run: copy(match.path) },
    ...fileActionItems(app, target),
    { label: "View", run: () => open(app, target, line) },
    { label: "Edit", run: () => editInEditor(app, target, line) },
  ];
}
