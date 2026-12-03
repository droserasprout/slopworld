//! Search form with an independent draft and results grouped by checkout and file.

import { For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { SearchDraft } from "../../app/services/search";
import { Button, Checkbox, EmptyState, Field, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import { showFileMenu } from "../../views/files/FileMenu";
import { ScopePicker } from "../../views/projects/ScopePicker";
import { openReader } from "../../views/readers/targets";
import type { SidebarTab } from "../registry";
import "./search.css";

export const searchTab: SidebarTab = {
  id: "search", title: "Search", icon: "⌕", key: "F4", order: 4, component: SearchTab,
};

const filters = [
  { key: "case", label: "Match case" },
  { key: "word", label: "Whole word" },
  { key: "regex", label: "Regex" },
  { key: "ignored", label: "Ignored" },
  { key: "hidden", label: "Hidden" },
] as const;

function SearchTab() {
  const app = useApp();
  const { projects, library, search } = app.services;
  const draft = useValue(search.draft);
  const submitted = useValue(search.submitted);
  const results = useValue(search.results.value);
  const loading = useValue(search.results.loading);
  const selected = useValue(projects.selected);
  onSettled(() => library.items.retain());

  function togglePathFilter(key: "useInclude" | "useExclude", checked: boolean): void {
    search.update({ [key]: checked });
    if (search.draft.get().q.trim()) search.submit();
  }

  function fieldSeed(key: keyof Pick<SearchDraft, "q" | "include" | "exclude">) {
    return (element: HTMLInputElement) => { element.value = search.draft.get()[key]; };
  }

  return (
    <section class="workspace-search">
      <ScopePicker />
      <form class="search-form" onSubmit={(event) => { event.preventDefault(); search.submit(); }}>
        <div class="search-query">
          <input class="input" type="search" placeholder="Search files" aria-label="Search files"
            ref={fieldSeed("q")} spellcheck={false} onInput={(e) => search.update({ q: e.currentTarget.value })} />
          <Button type="submit" kind="primary">Search</Button>
        </div>
        <div class="search-filters">
          <For each={filters}>{({ key, label }) =>
            <Checkbox label={label} checked={() => draft()[key]} onChange={(value) => search.update({ [key]: value })} />
          }</For>
          <Checkbox label="Include" checked={() => draft().useInclude} onChange={(checked) => togglePathFilter("useInclude", checked)} />
          <Checkbox label="Exclude" checked={() => draft().useExclude} onChange={(checked) => togglePathFilter("useExclude", checked)} />
        </div>
        <Show when={draft().useInclude}>
          <Field label="Include glob or directory"><input class="input mono" ref={fieldSeed("include")}
            onInput={(e) => search.update({ include: e.currentTarget.value })} /></Field>
        </Show>
        <Show when={draft().useExclude}>
          <Field label="Exclude glob or directory"><input class="input mono" ref={fieldSeed("exclude")}
            onInput={(e) => search.update({ exclude: e.currentTarget.value })} /></Field>
        </Show>
      </form>
      <Status busy={loading()} />
      <Show when={submitted() && !selected().length}>
        <EmptyState>Select a checkout to search.</EmptyState>
      </Show>
      <Show when={submitted() && !loading() && selected().length &&
        results()?.length && results()?.every((group) => !group.files.length && !group.error)}>
        <EmptyState>No matches.</EmptyState>
      </Show>
      <For each={results()} keyed={(group) => group.scope.key}>
        {(group) => (
          <Show when={group().files.length || group().error || group().truncated}>
            <section class="search-group">
              <h3>{group().scope.label}</h3>
              <Status error={group().error} />
              <Show when={group().truncated}><div class="browse-secondary">Results truncated. Narrow the search to see more.</div></Show>
              <For each={group().files} keyed={(file) => file.path}>
                {(file) => (
                  <details class="search-file" open>
                    <summary title={file().path}>{file().path} <span class="browse-secondary">({file().matches.length})</span></summary>
                    <For each={file().matches}>
                      {(hit) => {
                        const target = () => ({ scope: group().scope, path: file().path });
                        return (
                          <button class="search-hit" type="button" title={hit.text}
                            onClick={() => openReader(app, target(), Number(hit.line), "search")}
                            onDblClick={() => openReader(app, target(), Number(hit.line), "search", true)}
                            onContextMenu={(e) => {
                              e.preventDefault();
                              showFileMenu(app, target(), false, e.clientX, e.clientY, Number(hit.line));
                            }}>
                            <span class="search-line">{String(hit.line)}</span><span>{hit.text}</span>
                          </button>
                        );
                      }}
                    </For>
                  </details>
                )}
              </For>
            </section>
          </Show>
        )}
      </For>
    </section>
  );
}
