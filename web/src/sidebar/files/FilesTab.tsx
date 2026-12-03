//! Files sidebar. Folder components retain listings only while expanded.

import { createEffect, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { baseName, type FileTarget } from "../../app/services/files";
import { Button, Checkbox, EmptyState, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import { showFileMenu } from "../../views/files/FileMenu";
import { ScopePicker } from "../../views/projects/ScopePicker";
import { openReader } from "../../views/readers/targets";
import type { SidebarTab } from "../registry";
import { fileIcon } from "./icons";
import "./files.css";

export const filesTab: SidebarTab = {
  id: "files", title: "Files", icon: "▧", key: "F2", order: 2, component: FilesTab,
};

function FilesTab() {
  const { services: { projects, files, library, preferences } } = useApp();
  const scopes = useValue(projects.selected);
  const catalog = useValue(projects.catalog.value);
  const options = useValue(files.listingOptions);
  onSettled(() => library.items.retain());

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
      <Show when={catalog() && scopes().length === 0}>
        <EmptyState>Select a checkout to browse its files.</EmptyState>
      </Show>
      <ul class="files-tree">
        <For each={scopes()} keyed={(scope) => JSON.stringify([scope.key, scope.root])}>
          {(scope) => <FileRow target={{ scope: scope(), path: "" }} name={scope().label} directory />}
        </For>
      </ul>
    </div>
  );
}

function FileRow(props: { target: FileTarget; name: string; directory?: boolean; ignored?: boolean }) {
  const app = useApp();
  const files = app.services.files;
  const expanded = useValue(files.expanded);
  const isOpen = () => expanded().has(files.directoryKey(props.target));
  const focus = useValue(files.focus);
  const focused = () => focus()?.scope === props.target.scope.key && focus()?.path === props.target.path;
  let row!: HTMLDivElement;
  createEffect(focused, (on) => { if (on) row.scrollIntoView({ block: "nearest" }); });
  const menu = (event: MouseEvent, fromButton = false) => {
    event.preventDefault();
    event.stopPropagation();
    const point = (event.currentTarget as HTMLElement).getBoundingClientRect();
    showFileMenu(app, props.target, !!props.directory, fromButton ? point.left : event.clientX, fromButton ? point.bottom : event.clientY);
  };

  return (
    <li onContextMenu={(event) => menu(event)}>
      <div ref={row} class={["files-row", { ignored: props.ignored, focused: focused() }]}>
        <button type="button" class="files-node" title={props.name} aria-expanded={props.directory ? isOpen() ? "true" : "false" : undefined}
          onClick={() => {
            if (props.directory) files.setExpanded(props.target, !isOpen());
            else openReader(app, props.target);
          }}
          onDblClick={() => { if (!props.directory) openReader(app, props.target, undefined, "files", true); }}>
          <span class="files-chevron" aria-hidden="true">{props.directory ? isOpen() ? "▾" : "▸" : ""}</span>
          <Show when={fileIcon(props.name, !!props.directory)}>
            <img class="files-icon" src={fileIcon(props.name, !!props.directory)} alt="" />
          </Show>
          <span class="files-name">{props.name}</span>
        </button>
        <button type="button" class="files-more" aria-label={`Actions for ${props.name}`} onClick={(event) => menu(event, true)}>⋯</button>
      </div>
      <Show when={props.directory && isOpen()}>
        <Directory target={props.target} />
      </Show>
    </li>
  );
}

function Directory(props: { target: FileTarget }) {
  const { services: { files } } = useApp();
  const listing = files.listing(props.target);
  const result = useValue(listing.resource.value);
  const loading = useValue(listing.resource.loading);
  const error = useValue(listing.resource.error);
  onSettled(listing.retain);
  const child = (name: string) => ({
    scope: props.target.scope, path: props.target.path ? `${props.target.path}/${name}` : name,
  });

  return (
    <ul class="files-tree files-children">
      <Show when={loading() || error()}><li><Status busy={loading()} error={error()} /></li></Show>
      <Show when={error()}>
        <li><Button onClick={() => void listing.resource.refresh()}>Retry</Button></li>
      </Show>
      <Show when={result()?.truncated}><li class="browse-secondary">Listing truncated</li></Show>
      <For each={result()?.dirs}>
        {(name) => <FileRow name={name} target={child(name)} directory ignored={result()?.gitignoredDirs.includes(name)} />}
      </For>
      <For each={result()?.files}>
        {(name) => <FileRow name={baseName(name)} target={child(name)} ignored={result()?.gitignoredFiles.includes(name)} />}
      </For>
      <Show when={result() && !result()!.dirs.length && !result()!.files.length && !loading()}>
        <li class="browse-secondary">Empty folder</li>
      </Show>
    </ul>
  );
}
