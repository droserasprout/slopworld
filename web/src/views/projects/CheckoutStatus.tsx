//! Checkout catalog status above Files, Git and Search: loading and per-project
//! errors. Which checkouts show is chosen in the sidebar's project filter.

import { For } from "solid-js";
import { useApp } from "../../app/context";
import { Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import "./projects.css";

export function CheckoutStatus() {
  const {
    services: { projects },
  } = useApp();
  const projectFilter = useValue(projects.projectFilter);
  const catalog = useValue(projects.catalog.value);
  const loading = useValue(projects.catalog.loading);
  const error = useValue(projects.catalog.error);
  return (
    <div class="browse-scope">
      <Status busy={loading() && !catalog()} error={error()} />
      <For
        each={catalog()?.filter(({ project, error }) => error && (projectFilter()?.includes(project.id ?? "") ?? true))}
      >
        {(entry) => <Status error={`${entry.project.name}: ${entry.error}`} />}
      </For>
    </div>
  );
}
