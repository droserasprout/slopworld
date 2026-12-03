import { createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { Button, EmptyState, Field, Select, Status, TextInput } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import { editLibraryItem, libraryKinds } from "../../views/library/LibraryEditor";
import type { SidebarTab } from "../registry";

function LibraryTab() {
  const app = useApp();
  const service = app.services.library;
  const items = useValue(service.items.value);
  const loading = useValue(service.items.loading);
  const error = useValue(service.items.error);
  const connection = useValue(app.hub.status);
  const [kind, setKind] = createSignal<string>("");
  const [query, setQuery] = createSignal("");
  onSettled(() => service.watch());

  const filtered = () => (items() ?? []).filter((item) =>
    item.name && (!kind() || kind() === item.kind) && item.name.toLowerCase().includes(query().trim().toLowerCase()))
    .sort((a, b) => a.name!.localeCompare(b.name!));
  return (
    <section class="library-sidebar">
      <div class="library-actions">
        <Button kind="primary" disabled={connection().kind !== "connected"} onClick={() => editLibraryItem()}>New item</Button>
        <Button disabled={loading()} onClick={() => void service.items.refresh()}>Refresh</Button>
      </div>
      <Field label="Search Library"><TextInput type="search" onInput={setQuery} /></Field>
      <Field label="Kind"><Select value={kind} onChange={setKind} options={[{ value: "", label: "All kinds" }, ...libraryKinds]} /></Field>
      <Status busy={loading()} error={error()} />
      <Show when={items()}>
        <ul class="library-list">
          <For each={filtered()} keyed={(item) => item.name} fallback={<li><EmptyState>No matching items</EmptyState></li>}>
            {(item) => (
              <li><button type="button" onClick={() => app.workspace.open("library-item", { name: item().name! }, { reuseBy: ["name"] })}>
                <strong>{item().name}</strong>
                <span>{libraryKinds.find(({ value }) => value === item().kind)?.label}
                  {item().timerStatus?.state ? ` · ${item().timerStatus!.state}` : ""}</span>
              </button></li>
            )}
          </For>
        </ul>
      </Show>
    </section>
  );
}

export const libraryTab: SidebarTab = {
  id: "library", title: "Library", icon: "▤", key: "F6", order: 6, component: LibraryTab,
};
