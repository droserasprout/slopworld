//! Files sidebar (mod `FilesBrowser`, `FilesStore`): checkout headings, then a lazy tree.
//! Folders retain their listing only while expanded; loaded listings are polled because
//! the daemon has no filesystem event stream.

import { createEffect, For, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { baseName, type FileTarget } from "../../app/services/files";
import { Button, Checkbox } from "../../ui/kit/Fields";
import { openMenu } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { editInEditor, fileMenu, openFile, viewFile } from "../../views/files/FileMenu";
import { isImage, isText } from "../../views/files/fileTypes";
import { openFileDiff } from "../../views/git/gitDiffs";
import { ScopePicker } from "../../views/projects/ScopePicker";
import { HeadingRow, NoteRow, RowActions, useEmptyReason, type RowAct } from "../browse/BrowseRows";
import { checkoutHeadings } from "../browse/checkouts";
import type { SidebarTab } from "../registry";
import { fileIcon } from "./icons";
import "./files.css";
import { Icon } from "../../ui/kit/Icon";

export const filesTab: SidebarTab = {
  id: "files", title: "Files", icon: "files", key: "F2", order: 2, component: FilesTab,
  refresh: ({ services: { projects, files } }) => { void projects.catalog.refresh(); files.refresh(); },
};

/** Loaded folders refresh this often while Files is open (`FilesStore.AutoRefreshSeconds`). */
const POLL_MS = 2000;
const INDENT = 11;

function FilesTab() {
  const app = useApp();
  const { services: { projects, files, library, preferences }, hub } = app;
  const scopes = useValue(projects.selected);
  const options = useValue(files.listingOptions);
  const collapsed = useValue(files.folds.collapsed);
  // Diff buttons follow the cached Git status, as in the mod.
  const repos = useValue(app.services.git.repos);
  const emptyReason = useEmptyReason();
  const headings = () => (repos(), checkoutHeadings(scopes(), (scope) => app.services.git.branch(scope) ?? scope.branch));
  onSettled(() => library.items.retain());
  onSettled(() => {
    const timer = setInterval(() => { if (hub.connected) files.refresh(); }, POLL_MS);
    return () => clearInterval(timer);
  });

  return (
    <div class="workspace-files">
      <ScopePicker />
      <div class="browse-toolbar browse-tab-controls">
        <Checkbox checked={() => options().hidden} label="Hidden" onChange={(hidden) =>
          preferences.set("device", "sidebarHiddenFiles", hidden)} />
        <Checkbox checked={() => options().ignored} label="Ignored" onChange={(ignored) =>
          preferences.set("device", "sidebarIgnoredFiles", ignored)} />
        <Button onClick={() => { void projects.catalog.refresh(); files.refresh(); }}>Refresh</Button>
      </div>
      <Show when={!scopes().length}>
        <NoteRow>{emptyReason()}</NoteRow>
      </Show>
      <div class="browse-tree" role="tree">
        <For each={headings()} keyed={(heading) => heading.key}>
          {(heading) => (
            <Show when={!heading().parentKey || !collapsed().has(heading().parentKey!)}>
              <HeadingRow label={heading().label} depth={heading().depth} tooltip={heading().path || heading().label}
                mainCheckout={heading().mainCheckout} collapsed={collapsed().has(heading().key)}
                onToggle={() => files.folds.toggle(heading().key)}
                onMenu={heading().scope ? (x, y) => openMenu(x, y, fileMenu(app, { scope: heading().scope!, path: "" }, true, { heading: true })) : undefined} />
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

/** Text files offer View and Edit, changed ones Diff; images offer View (`FilesBrowser.Acts`). */
function rowActs(app: ReturnType<typeof useApp>, target: FileTarget): RowAct[] {
  const name = baseName(target.path);
  if (isImage(name)) return ["view"];
  if (!isText(name)) return [];
  return app.services.git.changedFile(target) ? ["view", "edit", "diff"] : ["view", "edit"];
}

function FileRow(props: { target: FileTarget; name: string; depth: number; directory?: boolean; empty?: boolean; ignored?: boolean }) {
  const app = useApp();
  const files = app.services.files;
  const expanded = useValue(files.expanded);
  const isOpen = () => expanded().has(files.directoryKey(props.target));
  const focus = useValue(files.focus);
  const focused = () => focus()?.scope === props.target.scope.key && focus()?.path === props.target.path;
  let row!: HTMLDivElement;
  createEffect(focused, (on) => { if (on) row.scrollIntoView({ block: "nearest" }); });
  const act = (action: RowAct) => {
    if (action === "view") viewFile(app, props.target);
    else if (action === "edit") editInEditor(app, props.target);
    else openFileDiff(app, props.target);
  };

  return (
    <>
      <div ref={row} role="treeitem" aria-expanded={props.directory && !props.empty ? isOpen() ? "true" : "false" : undefined}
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
        onDblClick={() => { if (!props.directory) openFile(app, props.target, true); }}
        onContextMenu={(event) => {
          event.preventDefault();
          openMenu(event.clientX, event.clientY, fileMenu(app, props.target, !!props.directory));
        }}>
        <span class="browse-chevron" aria-hidden="true">{props.directory && !props.empty ? <Icon slot={isOpen() ? "chevron_down" : "chevron_right"} /> : ""}</span>
        <Show when={fileIcon(props.name, !!props.directory)}>
          <img class="browse-file-icon" src={fileIcon(props.name, !!props.directory)} alt="" />
        </Show>
        <span class="browse-label">{props.name}</span>
        <Show when={!props.directory}>
          <span class="browse-hover"><RowActions acts={rowActs(app, props.target)} run={act} /></span>
        </Show>
      </div>
      <Show when={props.directory && isOpen()}>
        <Directory target={props.target} depth={props.depth + 1} />
      </Show>
    </>
  );
}

function Directory(props: { target: FileTarget; depth: number }) {
  const { services: { files } } = useApp();
  // A directory row keeps its listing; a different target mounts a new row.
  const target = untrack(() => props.target);
  const listing = files.listing(target);
  const result = useValue(listing.resource.value);
  const loading = useValue(listing.resource.loading);
  const error = useValue(listing.resource.error);
  onSettled(listing.retain);
  const child = (name: string) => ({
    scope: target.scope, path: target.path ? `${target.path}/${name}` : name,
  });

  return (
    <>
      {/* A refresh keeps the previous rows; only a first load or a failure shows a note. */}
      <Show when={error() || (loading() && !result())}>
        <NoteRow depth={props.depth} tone={error() ? "danger" : "faint"}>{error() ?? "Loading"}</NoteRow>
      </Show>
      <For each={result()?.dirs}>
        {(name) => <FileRow name={name} target={child(name)} depth={props.depth} directory
          empty={result()?.emptyDirs.includes(name)} ignored={result()?.gitignoredDirs.includes(name)} />}
      </For>
      <For each={result()?.files}>
        {(name) => <FileRow name={baseName(name)} target={child(name)} depth={props.depth}
          ignored={result()?.gitignoredFiles.includes(name)} />}
      </For>
      <Show when={result()?.truncated}>
        <NoteRow depth={props.depth}>More entries are not shown.</NoteRow>
      </Show>
    </>
  );
}
