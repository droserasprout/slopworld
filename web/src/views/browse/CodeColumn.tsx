//! The Code screen's column: the open files, search, then the checkouts or the search results.

import { For, onSettled, Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import { visiblePoll } from "../../platform/pageVisibility";
import { focusScreenContent } from "../../sidebar/browse/keyboardRows";
import { FoldAction, TabAction } from "../../sidebar/TabAction";
import { Icon } from "../../ui/kit/Icon";
import { useValue } from "../../ui/reactive";
import { inCode } from "../../workspace/layout";
import type { ViewDefinition } from "../registry";
import type { Screen } from "../screens";
import { CheckoutTree, checkoutFolds, refreshCheckouts } from "./CheckoutTree";
import { searching, setTreeMode, type TreeMode, toggleCode, treeMode } from "./codeScreen";
import { FilesFilter, StorageRoot } from "./FilesTree";
import { OpenFiles } from "./OpenFiles";
import { SearchForm, SearchResults, searchFolds } from "./Search";
import "./browse.css";

/** Loaded folders the daemon does not watch refresh this often while Code is open. */
const POLL_MS = 2000;

export function CodeColumn() {
  const app = useApp();
  const { files, git, projects, search, library, preferences } = app.services;
  const active = useValue(searching);
  const storage = useValue(projects.storageFocus);
  const checkoutsFolded = useValue(git.headings.toggled);
  const resultsFolded = useValue(search.folds.toggled);
  const results = useValue(search.results.value);
  const scopes = useValue(projects.selected);
  const layers = useValue(preferences.layers);
  // A storage folder lists files whatever the switch says.
  const mode = () => (storage() ? undefined : treeMode(layers()));
  let root!: HTMLElement;
  onSettled(() => library.items.retain());
  onSettled(() =>
    visiblePoll(app.hub.page, POLL_MS, () => {
      if (app.hub.connected) files.poll();
    }),
  );
  onSettled(() => focusOnRequest(app, () => root));
  const folds = () => (active() ? searchFolds : checkoutFolds);
  const folded = () => (checkoutsFolded(), resultsFolded(), results(), scopes(), folds().allFolded());

  return (
    <aside class="code-column" aria-label="Code" ref={root}>
      <SearchForm />
      <div class="code-lists">
        <OpenFiles />
        <div class="code-heading">
          <Show when={active()} fallback={<TreeSwitch mode={mode()} />}>
            <button type="button" class="code-back" onClick={() => searching.set(false)}>
              <Icon slot="arrow_left" /> Back to checkouts
            </button>
          </Show>
          <span class="code-heading-actions">
            <Show when={!active()}>
              <Show when={mode() !== "git"}>
                <FilesFilter />
              </Show>
              <TabAction icon="refresh" tip="Refresh every checkout." run={() => refreshCheckouts(app)} />
            </Show>
            <FoldAction folded={folded()} setAll={folds().setAll} />
          </span>
        </div>
        <Show when={active()} fallback={<Checkouts storage={storage()} />}>
          <SearchResults />
        </Show>
      </div>
    </aside>
  );
}

const MODES = [
  { mode: "files", icon: "files", label: "Files", tip: "Show every file of the checkouts." },
  { mode: "git", icon: "git", label: "Git", tip: "Show the changes and commits of the checkouts." },
] as const;

/** Files / Git: what the checkouts list. Neither is on over a storage folder, and either leaves it. */
function TreeSwitch(props: { mode: TreeMode | undefined }) {
  const app = useApp();
  return (
    <div class="code-switch" role="group" aria-label="Show in checkouts">
      <For each={MODES}>
        {({ mode, icon, label, tip }) => (
          <button
            type="button"
            title={tip}
            aria-pressed={props.mode === mode ? "true" : "false"}
            onClick={() => {
              app.services.projects.storageFocus.set(null);
              setTreeMode(app, mode);
            }}
          >
            <Icon slot={icon} /> {label}
          </button>
        )}
      </For>
    </div>
  );
}

function Checkouts(props: { storage: Parameters<typeof StorageRoot>[0]["scope"] | null }) {
  return (
    <Show when={props.storage} keyed fallback={<CheckoutTree />}>
      {(root) => <StorageRoot scope={root} />}
    </Show>
  );
}

/** Focus the screen's list, or its search field, when a key opened it. */
export function focusOnRequest(app: AppContext, root: () => HTMLElement): () => void {
  let seen = app.workspace.screenFocusRequest.get();
  const focus = (search: boolean) => requestAnimationFrame(() => focusScreenContent(root(), search));
  // The request that opened this screen came before it was drawn.
  if (Date.now() - seen.at < 500) focus(seen.search);
  return app.workspace.screenFocusRequest.subscribe((request) => {
    if (request === seen) return;
    seen = request;
    focus(request.search);
  });
}

/** Code with no file on show. The column itself belongs to the shell (`WorkspaceView`). */
export const browseView: ViewDefinition = {
  id: "browse",
  icon: "files",
  title: () => "Code",
  component: () => (
    <div class="code-empty">
      <p>Pick a file or a change to open it here.</p>
      <p class="muted">Files opened from a terminal go beside the agent.</p>
    </div>
  ),
};

export const codeScreen: Screen = {
  id: "code",
  title: "Code",
  command: "sidebar.files",
  keys: ["F2", "F3"],
  shows: inCode,
  toggle: toggleCode,
  refresh: refreshCheckouts,
  folds: {
    allFolded: () => (searching.get() ? searchFolds : checkoutFolds).allFolded(),
    setAll: (folded) => (searching.get() ? searchFolds : checkoutFolds).setAll(folded),
  },
};
