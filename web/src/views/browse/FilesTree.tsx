//! Files of the Code screen: a lazy tree for each checkout, or for one storage folder.
//! Folders retain their listing only while expanded; loaded listings are polled because
//! the daemon has no filesystem event stream.

import { createEffect, For, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { baseName, type FileTarget } from "../../app/services/files";
import type { BrowseScope } from "../../app/services/projects";
import { HeadingRow, NoteRow } from "../../sidebar/browse/BrowseRows";
import { FileRowActions } from "../../sidebar/browse/FileRowActions";
import { keyboardRows } from "../../sidebar/browse/keyboardRows";
import { TabAction } from "../../sidebar/TabAction";
import { openMenu, openMenuUnder } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { fileMenu, openFile } from "../files/FileMenu";
import { openTrees, setTreeOpen } from "./codeScreen";
import { fileIcon } from "./fileIcons";
import "./files.css";
import { Icon } from "../../ui/kit/Icon";

/** The Dotfiles / Gitignored filter. */
export function FilesFilter() {
  const {
    services: { files, preferences },
  } = useApp();
  const options = useValue(files.listingOptions);
  const filtering = () => !options().hidden || !options().ignored;
  const toggle = (key: "sidebarHiddenFiles" | "sidebarIgnoredFiles") =>
    preferences.set("device", key, preferences.layers.get().device[key] !== true);
  return (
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
  );
}

const INDENT = 11;

/** A checkout's whole tree, folded under its changes until opened. */
export function AllFiles(props: { scope: BrowseScope; depth: number }) {
  const app = useApp();
  const open = useValue(openTrees);
  const shown = () => open().has(props.scope.key);
  return (
    <>
      <div
        class="browse-row directory section"
        role="treeitem"
        tabindex="-1"
        aria-level={props.depth + 1}
        aria-expanded={shown() ? "true" : "false"}
        style={{ "padding-inline-start": `calc(var(--space-2) + ${props.depth * INDENT}px)` }}
        title="Every file of this checkout. Right-click to create one."
        onClick={() => setTreeOpen(props.scope.key, !shown())}
        onContextMenu={(event) => {
          event.preventDefault();
          openMenu(
            event.clientX,
            event.clientY,
            fileMenu(app, { scope: props.scope, path: "" }, true, { heading: true }),
          );
        }}
      >
        <span class="browse-chevron" aria-hidden="true">
          <Icon slot={shown() ? "chevron_down" : "chevron_right"} />
        </span>
        <span class="browse-label git-all-files">All files</span>
      </div>
      <Show when={shown()}>
        <div role="group" aria-label={`All files of ${props.scope.label}`}>
          <Directory target={{ scope: props.scope, path: "" }} depth={props.depth} />
        </div>
      </Show>
    </>
  );
}

/**
 * A storage folder as the only root. A reveal leaves it, and the heading menu also offers the way back to the checkouts.
 */
export function StorageRoot(props: { scope: BrowseScope }) {
  const app = useApp();
  const { files, projects } = app.services;
  const collapsed = useValue(files.folds.collapsed);
  const back = () => projects.storageFocus.set(null);
  return (
    <div class="browse-tree" role="tree" aria-label={props.scope.label} ref={keyboardRows}>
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

  return (
    <>
      <div
        ref={row}
        role="treeitem"
        tabindex="-1"
        aria-level={props.depth + 1}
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
            <FileRowActions target={props.target} />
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
