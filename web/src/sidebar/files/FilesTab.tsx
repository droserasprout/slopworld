//! Files sidebar: checkout headings, then a lazy tree.
//! Folders retain their listing only while expanded; loaded listings are polled because
//! the daemon has no filesystem event stream.

import { createEffect, For, onSettled, Show, untrack } from "solid-js";
import { type AppContext, currentApp, useApp } from "../../app/context";
import { baseName, type FileTarget } from "../../app/services/files";
import type { BrowseScope } from "../../app/services/projects";
import { visiblePoll } from "../../platform/pageVisibility";
import { openMenu, openMenuUnder } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { editInEditor, fileMenu, openFile, viewFile } from "../../views/files/FileMenu";
import { isImage, isText } from "../../views/files/fileTypes";
import { openFileDiff } from "../../views/git/gitDiffs";
import { CheckoutStatus } from "../../views/projects/CheckoutStatus";
import { HeadingRow, NoteRow, type RowAct, RowActions, useEmptyReason } from "../browse/BrowseRows";
import { checkoutHeadings } from "../browse/checkouts";
import type { SidebarTab } from "../registry";
import { FoldAction, TabAction } from "../TabAction";
import { fileIcon } from "./icons";
import "./files.css";
import { Icon } from "../../ui/kit/Icon";

/** Checkout heading keys of the shown checkouts: what Fold all folds. */
function headingKeys(app: AppContext): string[] {
  const storage = app.services.projects.storageFocus.get();
  if (storage) return [storage.key];
  return checkoutHeadings(app.services.projects.selected.get(), (scope) => scope.branch).map(({ key }) => key);
}

const fileFolds = {
  allFolded: () => {
    const keys = headingKeys(currentApp());
    return keys.length > 0 && keys.every((key) => currentApp().services.files.folds.isCollapsed(key));
  },
  setAll: (folded: boolean) => currentApp().services.files.folds.setAll(headingKeys(currentApp()), folded),
};

export const filesTab: SidebarTab = {
  id: "files",
  title: "Files",
  icon: "files",
  key: "F2",
  order: 2,
  component: FilesTab,
  actions: FilesActions,
  refresh: ({ services: { projects, files } }) => {
    void projects.catalog.refresh();
    files.refresh();
  },
  folds: fileFolds,
};

/** Fold all and the Dotfiles / Gitignored filter. */
function FilesActions() {
  const {
    services: { files, preferences, projects },
  } = useApp();
  const collapsed = useValue(files.folds.collapsed);
  const scopes = useValue(projects.selected);
  const options = useValue(files.listingOptions);
  const folded = () => (collapsed(), scopes(), fileFolds.allFolded());
  const filtering = () => !options().hidden || !options().ignored;
  const toggle = (key: "sidebarHiddenFiles" | "sidebarIgnoredFiles") =>
    preferences.set("device", key, preferences.layers.get().device[key] !== true);
  return (
    <>
      <FoldAction folded={folded()} setAll={fileFolds.setAll} />
      <TabAction
        icon="filter"
        active={filtering()}
        tip={
          filtering()
            ? "Dotfiles or Git-ignored files are hidden. Click to change the filters."
            : "All files shown. Click to choose which files to show."
        }
        reset={() => {
          preferences.set("device", "sidebarHiddenFiles", true);
          preferences.set("device", "sidebarIgnoredFiles", true);
        }}
        run={(anchor) =>
          openMenuUnder(anchor, () => [
            {
              label: "Dotfiles",
              checked: files.listingOptions.get().hidden,
              keepOpen: true,
              run: () => toggle("sidebarHiddenFiles"),
            },
            {
              label: "Gitignored",
              checked: files.listingOptions.get().ignored,
              keepOpen: true,
              run: () => toggle("sidebarIgnoredFiles"),
            },
          ])
        }
      />
    </>
  );
}

/** Loaded folders refresh this often while Files is open (`FilesStore.AutoRefreshSeconds`). */
const POLL_MS = 2000;
const INDENT = 11;

function FilesTab() {
  const app = useApp();
  const {
    services: { projects, files, library },
    hub,
  } = app;
  const scopes = useValue(projects.selected);
  const storage = useValue(projects.storageFocus);
  const collapsed = useValue(files.folds.collapsed);
  // Diff buttons follow the cached Git status.
  const repos = useValue(app.services.git.repos);
  const emptyReason = useEmptyReason();
  const headings = () => (
    repos(), checkoutHeadings(scopes(), (scope) => app.services.git.branch(scope) ?? scope.branch)
  );
  onSettled(() => library.items.retain());
  // Expanded folders list again only while the page is shown.
  onSettled(() =>
    visiblePoll(hub.page, POLL_MS, () => {
      if (hub.connected) files.refresh();
    }),
  );

  return (
    <div class="workspace-files">
      <Show
        when={storage()}
        keyed
        fallback={
          <>
            <CheckoutStatus />
            <Show when={!scopes().length}>
              <NoteRow>{emptyReason()}</NoteRow>
            </Show>
          </>
        }
      >
        {(root) => <StorageRoot scope={root} />}
      </Show>
      <div class="browse-tree" role="tree">
        <For each={storage() ? [] : headings()} keyed={(heading) => heading.key}>
          {(heading) => (
            <Show when={!heading().parentKey || !collapsed().has(heading().parentKey!)}>
              <HeadingRow
                label={heading().label}
                depth={heading().depth}
                tooltip={heading().path || heading().label}
                mainCheckout={heading().mainCheckout}
                collapsed={collapsed().has(heading().key)}
                onToggle={() => files.folds.toggle(heading().key)}
                onMenu={
                  heading().scope
                    ? (x, y) =>
                        openMenu(x, y, fileMenu(app, { scope: heading().scope!, path: "" }, true, { heading: true }))
                    : undefined
                }
              />
              <Show when={heading().scope && !collapsed().has(heading().key)}>
                <Directory target={{ scope: heading().scope!, path: "" }} depth={heading().depth + 1} />
              </Show>
            </Show>
          )}
        </For>
      </div>
    </div>
  );
}

/**
 * A storage folder as the only root. A reveal leaves it, and the heading menu also offers the way back to the checkouts.
 */
function StorageRoot(props: { scope: BrowseScope }) {
  const app = useApp();
  const { files, projects } = app.services;
  const collapsed = useValue(files.folds.collapsed);
  const back = () => projects.storageFocus.set(null);
  return (
    <div class="browse-tree" role="tree">
      <HeadingRow
        label={props.scope.label}
        depth={0}
        tooltip={props.scope.root}
        collapsed={collapsed().has(props.scope.key)}
        onToggle={() => files.folds.toggle(props.scope.key)}
        onMenu={(x, y) =>
          openMenu(x, y, [
            { label: "Show projects", run: back },
            { label: "", separator: true },
            ...fileMenu(app, { scope: props.scope, path: "" }, true, { heading: true }),
          ])
        }
      />
      <Show when={!collapsed().has(props.scope.key)}>
        <Directory target={{ scope: props.scope, path: "" }} depth={1} />
      </Show>
    </div>
  );
}

/** Text files offer View and Edit, changed ones Diff; images offer View (`FilesBrowser.Acts`); SVG is both. */
function rowActs(app: ReturnType<typeof useApp>, target: FileTarget): RowAct[] {
  const name = baseName(target.path);
  if (isImage(name) && !isText(name)) return ["view"];
  if (!isText(name)) return [];
  return app.services.git.changedFile(target) ? ["view", "edit", "diff"] : ["view", "edit"];
}

function FileRow(props: {
  target: FileTarget;
  name: string;
  depth: number;
  directory?: boolean;
  empty?: boolean;
  ignored?: boolean;
}) {
  const app = useApp();
  const files = app.services.files;
  const expanded = useValue(files.expanded);
  const isOpen = () => expanded().has(files.directoryKey(props.target));
  const focus = useValue(files.focus);
  const focused = () => focus()?.scope === props.target.scope.key && focus()?.path === props.target.path;
  let row!: HTMLDivElement;
  createEffect(focused, (on) => {
    if (on) row.scrollIntoView({ block: "nearest" });
  });
  const act = (action: RowAct) => {
    if (action === "view") viewFile(app, props.target);
    else if (action === "edit") editInEditor(app, props.target);
    else openFileDiff(app, props.target);
  };

  return (
    <>
      <div
        ref={row}
        role="treeitem"
        aria-expanded={props.directory && !props.empty ? (isOpen() ? "true" : "false") : undefined}
        class={["browse-row", { directory: props.directory, ignored: props.ignored, selected: focused() }]}
        style={{ "padding-inline-start": `calc(var(--space-2) + ${props.depth * INDENT}px)` }}
        title={props.name}
        onClick={() => {
          if (props.directory) files.setExpanded(props.target, !isOpen());
          else {
            files.focus.set({ scope: props.target.scope.key, path: props.target.path });
            openFile(app, props.target);
          }
        }}
        onDblClick={() => {
          if (!props.directory) openFile(app, props.target, true);
        }}
        onContextMenu={(event) => {
          event.preventDefault();
          openMenu(event.clientX, event.clientY, fileMenu(app, props.target, !!props.directory));
        }}
      >
        <span class="browse-chevron" aria-hidden="true">
          {props.directory && !props.empty ? <Icon slot={isOpen() ? "chevron_down" : "chevron_right"} /> : ""}
        </span>
        <Show when={fileIcon(props.name, !!props.directory)}>
          <img class="browse-file-icon" src={fileIcon(props.name, !!props.directory)} alt="" />
        </Show>
        <span class="browse-label">{props.name}</span>
        <Show when={!props.directory}>
          <span class="browse-hover">
            <RowActions acts={rowActs(app, props.target)} run={act} />
          </span>
        </Show>
      </div>
      <Show when={props.directory && isOpen()}>
        <Directory target={props.target} depth={props.depth + 1} />
      </Show>
    </>
  );
}

function Directory(props: { target: FileTarget; depth: number }) {
  const {
    services: { files },
  } = useApp();
  // A directory row keeps its listing; a different target mounts a new row.
  const target = untrack(() => props.target);
  const listing = files.listing(target);
  const result = useValue(listing.resource.value);
  const loading = useValue(listing.resource.loading);
  const error = useValue(listing.resource.error);
  onSettled(listing.retain);
  const child = (name: string) => ({
    scope: target.scope,
    path: target.path ? `${target.path}/${name}` : name,
  });

  return (
    <>
      {/* A refresh keeps the previous rows; only a first load or a failure shows a note. */}
      <Show when={error() || (loading() && !result())}>
        <NoteRow depth={props.depth} tone={error() ? "danger" : "faint"}>
          {error() ?? "Loading"}
        </NoteRow>
      </Show>
      <For each={result()?.dirs}>
        {(name) => (
          <FileRow
            name={name}
            target={child(name)}
            depth={props.depth}
            directory
            empty={result()?.emptyDirs.includes(name)}
            ignored={result()?.gitignoredDirs.includes(name)}
          />
        )}
      </For>
      <For each={result()?.files}>
        {(name) => (
          <FileRow
            name={baseName(name)}
            target={child(name)}
            depth={props.depth}
            ignored={result()?.gitignoredFiles.includes(name)}
          />
        )}
      </For>
      <Show when={result()?.truncated}>
        <NoteRow depth={props.depth}>More entries are not shown.</NoteRow>
      </Show>
    </>
  );
}
