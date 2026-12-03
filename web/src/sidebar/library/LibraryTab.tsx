import { createSignal, For, onSettled, Show } from "solid-js";
import { creationMenu, libraryCreationEntries } from "../../app/creation";
import { useApp } from "../../app/context";
import { Button, EmptyState, Field, Select, Status, TextInput } from "../../ui/kit/Fields";
import { openMenuUnder } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { openAgentFromTemplate, openTemplateEditor } from "../../views/agents/SessionEditor";
import { libraryKinds } from "../../views/library/LibraryEditor";
import type { SidebarTab } from "../registry";

function LibraryTab() {
  const app = useApp();
  const service = app.services.library;
  const items = useValue(service.items.value);
  const templateCatalog = app.services.launchCatalog.templates;
  const templates = useValue(templateCatalog.value);
  const templateError = useValue(templateCatalog.error);
  const loading = useValue(service.items.loading);
  const error = useValue(service.items.error);
  const connection = useValue(app.hub.status);
  const [kind, setKind] = createSignal<string>("");
  const [query, setQuery] = createSignal("");
  onSettled(() => service.watch());

  const matches = (name: string) => name.toLowerCase().includes(query().trim().toLowerCase());
  const filtered = () => (items() ?? []).filter((item) =>
    item.name && (!kind() || kind() === item.kind) && matches(item.name))
    .sort((a, b) => a.name!.localeCompare(b.name!));
  const shownTemplates = () => !kind() || kind() === "template"
    ? (templates() ?? []).filter(({ name }) => matches(name)).sort((a, b) => a.name.localeCompare(b.name))
    : [];
  return (
    <section class="library-sidebar">
      <div class="library-actions">
        <Button kind="primary" disabled={connection().kind !== "connected"}
          onClick={(event) => openMenuUnder(event.currentTarget, creationMenu(libraryCreationEntries()))}>New item</Button>
        <Button disabled={loading()} onClick={() => {
          void service.items.refresh();
          void templateCatalog.refresh();
        }}>Refresh</Button>
      </div>
      <Field label="Search Library"><TextInput type="search" onInput={setQuery} /></Field>
      <Field label="Kind"><Select value={kind} onChange={setKind}
        options={[{ value: "", label: "All kinds" }, { value: "template", label: "Agent template" }, ...libraryKinds]} /></Field>
      <Status busy={loading()} error={error() ?? templateError()} />
      <Show when={items() || templates()}>
        <ul class="library-list">
          <For each={shownTemplates()} keyed={({ name }) => name}>
            {(template) =>
              <li><button type="button" onClick={(event) => openMenuUnder(event.currentTarget, [
                { label: "New agent from template", run: () => openAgentFromTemplate(template()) },
                { label: "Edit", run: () => openTemplateEditor(template()) },
                { label: "Duplicate", run: () => openTemplateEditor(template(), true) },
              ])}>
                <strong>{template().name}</strong>
                <span>{template().description || "Agent template"}</span>
              </button></li>
            }
          </For>
          <For each={filtered()} keyed={(item) => item.name}>
            {(item) => (
              <li><button type="button" onClick={() => app.workspace.open("library-item", { name: item().name! }, { reuseBy: ["name"] })}>
                <strong>{item().name}</strong>
                <span>{libraryKinds.find(({ value }) => value === item().kind)?.label}
                  {item().timerStatus?.state ? ` · ${item().timerStatus!.state}` : ""}</span>
              </button></li>
            )}
          </For>
          <Show when={!filtered().length && !shownTemplates().length}><li><EmptyState>No matching items</EmptyState></li></Show>
        </ul>
      </Show>
    </section>
  );
}

export const libraryTab: SidebarTab = {
  id: "library", title: "Library", icon: "▤", key: "F6", order: 6, component: LibraryTab,
};
