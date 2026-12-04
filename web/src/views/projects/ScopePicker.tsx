//! Checkout filter shared by the workspace browsing tabs.

import { For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { Button, Checkbox, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import "./projects.css";

export function ScopePicker() {
  const { services: { projects }, workspace } = useApp();
  const allScopes = useValue(projects.scopes);
  const projectFilter = useValue(projects.projectFilter);
  const scopes = () => allScopes().filter(({ projectId }) => projectFilter()?.includes(projectId) ?? true);
  const selection = useValue(projects.selection);
  const selected = useValue(projects.selected);
  const catalog = useValue(projects.catalog.value);
  const loading = useValue(projects.catalog.loading);
  const error = useValue(projects.catalog.error);

  function toggle(key: string, enabled: boolean): void {
    const keys = projects.selection.get() ?? projects.scopes.get().map((scope) => scope.key);
    projects.setSelection(enabled ? [...keys.filter((item) => item !== key), key] : keys.filter((item) => item !== key));
  }

  return (
    <div class="browse-scope">
      <div class="browse-toolbar">
        <details class="scope-picker">
          <summary>{selection() === null ? "All checkouts" : `${selected().length} selected`}</summary>
          <div class="scope-picker-options">
            <Checkbox checked={() => selection() === null} label="All checkouts"
              onChange={(enabled) => projects.setSelection(enabled ? null : [])} />
            <For each={scopes()}>
              {(scope) => <Checkbox checked={() => selection() === null || selection()!.includes(scope.key)}
                label={scope.label} onChange={(enabled) => toggle(scope.key, enabled)} />}
            </For>
            <Show when={!scopes().length && !loading()}>
              <span class="browse-secondary">No ready checkouts</span>
            </Show>
          </div>
        </details>
        <Button onClick={() => workspace.open("projects", {}, { reuseBy: [] })}>Projects</Button>
      </div>
      <Status busy={loading() && !catalog()} error={error()} />
      <For each={catalog()?.filter(({ project, error }) => error && (projectFilter()?.includes(project.id ?? "") ?? true))}>
        {(entry) => <Status error={`${entry.project.name}: ${entry.error}`} />}
      </For>
    </div>
  );
}
