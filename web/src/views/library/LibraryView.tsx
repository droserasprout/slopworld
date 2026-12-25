//! The Library screen: a search field and type selector over foldable sections in type order,
//! and beside them the selected entry in full with its buttons. A narrow screen shows the list
//! or the entry. Click selects; right-click selects and opens the row menu.

import { createEffect, createMemo, For, onSettled, Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import { creationMenu, libraryCreationEntries } from "../../app/creation";
import { Value } from "../../hub/value";
import { HeadingRow, NoteRow } from "../../sidebar/browse/BrowseRows";
import { keyboardRows } from "../../sidebar/browse/keyboardRows";
import { FilterSelection } from "../../sidebar/filterSelection";
import { hasMenu, rowTooltip } from "../../sidebar/library/libraryDetails";
import {
  buildSections,
  CATEGORY_ORDER,
  type LibraryRow,
  MAIN_CATEGORIES,
  NO_PROJECT,
  projectFilterLabel,
} from "../../sidebar/library/libraryModel";
import { TabAction } from "../../sidebar/TabAction";
import { Button, TextInput } from "../../ui/kit/Fields";
import { fail } from "../../ui/kit/failure";
import { Icon } from "../../ui/kit/Icon";
import { type MenuItem, openMenuUnder } from "../../ui/kit/overlay";
import { Selector } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { focusOnRequest } from "../browse/CodeColumn";
import type { ViewDefinition, ViewProps } from "../registry";
import { type Screen, toggleScreen } from "../screens";
import { LibraryDetails } from "./LibraryDetails";
import { openRowMenu } from "./libraryActions";
import "../../sidebar/browse/browse.css";
import "../../sidebar/library/library.css";

// View state outlives the tab; folds are in memory only.
const projectFilter = new Value(new FilterSelection<string>());
const folded = new Value<ReadonlySet<string>>(new Set());
const selectedKey = new Value<string | null>(null);
const query = new Value("");
const kind = new Value("");
/** Section keys in the last build, for Fold all. */
const shownSections = new Value<readonly string[]>([]);

function setProjectFilter(next: FilterSelection<string>): void {
  projectFilter.set(next);
  // Catalog rows ("action:") are selected only while visible.
  if (selectedKey.get()?.startsWith("action:")) selectedKey.set(null);
}

function resetLibraryProjectFilter(): void {
  setProjectFilter(projectFilter.get().selectAll());
}

function projectNames(app: AppContext): string[] {
  return (app.services.projects.catalog.value.get() ?? [])
    .flatMap(({ project }) => (project.name ? [project.name] : []))
    .sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
}

function projectFilterItems(app: AppContext): MenuItem[] {
  const all = () => [...projectNames(app), NO_PROJECT];
  return [
    {
      label: "All projects",
      checked: () => projectFilter.get().allSelected,
      keepOpen: true,
      run: () => setProjectFilter(projectFilter.get().toggleAll()),
    },
    ...all().map(
      (key): MenuItem => ({
        label: key,
        checked: () => projectFilter.get().contains(key),
        keepOpen: true,
        run: () => setProjectFilter(projectFilter.get().toggle(key, all())),
      }),
    ),
  ];
}

export function refreshLibrary(app: AppContext): Promise<void> {
  const { projects, library, launchCatalog } = app.services;
  return Promise.all([
    projects.catalog.refresh(),
    library.items.refresh(),
    launchCatalog.templates.refresh(),
    launchCatalog.presets.refresh(),
  ]).then(() => undefined);
}

function allFolded(sections = shownSections.get(), folds = folded.get()): boolean {
  return sections.length > 0 && sections.every((key) => folds.has(key));
}

function setAllFolded(value: boolean): void {
  folded.set(value ? new Set([...shownSections.get(), ...MAIN_CATEGORIES]) : new Set());
}

function LibraryActions() {
  const app = useApp();
  const foldState = useValue(folded);
  const sections = useValue(shownSections);
  const filter = useValue(projectFilter);
  const isFolded = () => allFolded(sections(), foldState());
  const filtering = () => !filter().allSelected;
  return (
    <>
      <TabAction
        icon={isFolded() ? "expand_all" : "collapse_all"}
        tip={isFolded() ? "Unfold all." : "Fold all."}
        run={() => setAllFolded(!isFolded())}
      />
      <TabAction
        icon="filter"
        active={filtering()}
        tip={
          filtering()
            ? `Showing ${projectFilterLabel(filter())} in Library. Click to change the project filter.`
            : "Library shows every project. Click to filter the list."
        }
        reset={resetLibraryProjectFilter}
        run={(anchor) => openMenuUnder(anchor, () => projectFilterItems(app))}
      />
      <TabAction
        icon="refresh"
        tip="Refresh the Library data."
        run={() => void refreshLibrary(app).catch((error) => fail("Refresh the Library", error))}
      />
    </>
  );
}

function LibraryView(props: ViewProps) {
  const app = useApp();
  const { library, launchCatalog, projects } = app.services;
  const items = useValue(library.items.value);
  const itemsError = useValue(library.items.error);
  const templates = useValue(launchCatalog.templates.value);
  const templatesError = useValue(launchCatalog.templates.error);
  const presets = useValue(launchCatalog.presets.value);
  const presetsError = useValue(launchCatalog.presets.error);
  const catalog = useValue(projects.catalog.value);
  const catalogError = useValue(projects.catalog.error);
  const status = useValue(app.hub.status);
  const filter = useValue(projectFilter);
  const foldState = useValue(folded);
  const selected = useValue(selectedKey);
  const search = useValue(query);
  const type = useValue(kind);
  let root!: HTMLElement;
  let list!: HTMLDivElement;

  createEffect(
    () => props.visible(),
    (visible) => {
      if (!visible) return;
      const releases = [
        library.watch(),
        library.temporaryRoot.retain(),
        launchCatalog.presets.retain(),
        projects.catalog.retain(),
      ];
      // Entering the screen reads every source again.
      void refreshLibrary(app).catch(() => {});
      return () => {
        for (const release of releases) release();
      };
    },
  );
  onSettled(() => focusOnRequest(app, () => root));

  const sections = createMemo(() =>
    buildSections({
      items: items() ?? [],
      templates: templates() ?? [],
      projects: (catalog() ?? []).map(({ project, worktrees }) => ({ project, worktrees })),
      sandboxPresets: presets()?.presets ?? [],
      appPresets: presets()?.commands ?? [],
      query: search(),
      kind: type(),
      projectFilter: filter(),
    }),
  );
  // Fold All reads the shown sections from outside the component.
  createEffect(sections, (built) => {
    shownSections.set(built.map(({ key }) => key));
  });
  const selectedRow = createMemo(() => {
    const key = selected();
    if (!key) return undefined;
    for (const section of sections()) for (const row of section.rows) if (row.key === key) return row;
    return undefined;
  });

  const error = () => itemsError() ?? templatesError() ?? presetsError() ?? catalogError();
  const empty = () =>
    status().kind !== "connected"
      ? `daemon ${status().kind}`
      : search() || type()
        ? "No matching entries."
        : !filter().allSelected
          ? `No library entries in ${projectFilterLabel(filter())}.`
          : "No library entries yet. Create one with New.";

  const click = (event: MouseEvent, row: LibraryRow) => {
    if (event.button === 0 || hasMenu(row.target)) selectedKey.set(row.key);
    if (event.button === 2) {
      event.preventDefault();
      openRowMenu(app, row.target, { x: event.clientX, y: event.clientY });
    }
  };
  const toggleFold = (key: string) => {
    const next = new Set(folded.get());
    if (!next.delete(key)) next.add(key);
    folded.set(next);
  };

  return (
    <section class={["library-view", { picked: !!selectedRow() }]} aria-label="Library" ref={root}>
      <div class="library-column">
        <header class="screen-head">
          <h1>Library</h1>
          <LibraryActions />
          <Button
            kind="primary"
            onClick={(event) => openMenuUnder(event.currentTarget, () => creationMenu(libraryCreationEntries()))}
          >
            New
          </Button>
        </header>
        <div class="library-tools">
          <TextInput
            type="search"
            label="Search library"
            placeholder="Search library"
            value={search()}
            onInput={(value) => {
              query.set(value);
              list.scrollTop = 0;
            }}
          />
          <Selector
            value={() => type()}
            onChange={(value) => {
              kind.set(value);
              list.scrollTop = 0;
            }}
            options={[{ value: "", label: "All types" }, ...CATEGORY_ORDER.map((value) => ({ value, label: value }))]}
          />
        </div>
        <Show when={error()}>
          {(message) => (
            <div class="library-error" title={message()}>
              <span role="alert">{message()}</span>
              <Button kind="plain" onClick={() => void refreshLibrary(app).catch(() => {})}>
                Retry
              </Button>
            </div>
          )}
        </Show>
        <div
          class="library-list"
          ref={(element) => {
            list = element;
            keyboardRows(element);
          }}
          role="tree"
          aria-label="Library entries"
        >
          <Show when={sections().length} fallback={<NoteRow>{empty()}</NoteRow>}>
            <For each={sections()} keyed={(section) => section.key}>
              {(section) => (
                <>
                  <HeadingRow
                    label={section().key}
                    depth={0}
                    collapsed={foldState().has(section().key)}
                    tooltip={section().key}
                    tail={<span class="browse-figure faint">{section().rows.length}</span>}
                    onToggle={() => toggleFold(section().key)}
                  />
                  <Show when={!foldState().has(section().key)}>
                    <For each={section().rows} keyed={(row) => row.key}>
                      {(row) => (
                        <div
                          class={["browse-row", "library-row", { selected: selected() === row().key }]}
                          role="treeitem"
                          tabindex="-1"
                          aria-level={2}
                          aria-selected={selected() === row().key ? "true" : "false"}
                          title={rowTooltip(row())}
                          onClick={(event) => click(event, row())}
                          onContextMenu={(event) => click(event, row())}
                        >
                          <Icon slot={row().icon} class="browse-icon library-icon" />
                          <span class="browse-label">{row().label}</span>
                        </div>
                      )}
                    </For>
                  </Show>
                </>
              )}
            </For>
          </Show>
        </div>
      </div>
      {/* A refresh hands over new row objects: the pane is rebuilt, and its scroll lost, only for another entry. */}
      <For
        each={selectedRow() ? [selectedRow()!] : []}
        keyed={(row) => row.key}
        fallback={<p class="library-hint">Pick an entry to read, run or edit it.</p>}
      >
        {(row) => <LibraryDetails row={row()} onBack={() => selectedKey.set(null)} />}
      </For>
    </section>
  );
}

export const libraryView: ViewDefinition = {
  id: "library",
  icon: "library",
  title: () => "Library",
  component: LibraryView,
};

export const libraryScreen: Screen = {
  id: "library",
  title: "Library",
  command: "sidebar.library",
  keys: ["F6"],
  shows: ({ view }) => view === "library",
  toggle: (app) => toggleScreen(app, "library"),
  refresh: (app) => {
    app.commands.run("library.refresh");
  },
  folds: { allFolded: () => allFolded(), setAll: setAllFolded },
};
