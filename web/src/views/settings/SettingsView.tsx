//! Settings pane: the grouped page list and the selected page (mod `OptionsView`).
//! Pages live in `pages/` and are listed in `pages.tsx`.

import { createSignal, For, onCleanup, onSettled, Show } from "solid-js";
import type { AppContext } from "../../app/context";
import { useApp } from "../../app/context";
import { Value } from "../../hub/value";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition } from "../registry";
import { resolvePage, settingsPages, type PageId } from "./pages";
import "./settings.css";

export const settingsView: ViewDefinition = {
  id: "settings",
  icon: "gear",
  title: () => "Settings",
  component: SettingsView,
};

interface PageRequest {
  page: PageId;
  newPreset: boolean;
  agent?: string;
}

const requestedPage = new Value<PageRequest | undefined>(undefined);

export function openSettings(app: AppContext, page?: PageId, newPreset = false): void {
  if (page) requestedPage.set({ page, newPreset });
  app.workspace.open("settings", {}, { reuseBy: [] });
}

export function openAgentStorage(app: AppContext, agent: string): void {
  requestedPage.set({ page: "storage", newPreset: false, agent });
  app.workspace.open("settings", {}, { reuseBy: [] });
}

function SettingsView() {
  const [page, setPage] = createSignal<PageId>("interface");
  const newPreset = new Value(false);
  const storageAgent = new Value("");
  const take = (request: PageRequest | undefined) => {
    if (!request) return;
    requestedPage.set(undefined);
    storageAgent.set(request.agent ?? "");
    setPage(request.page);
    newPreset.set(request.newPreset);
  };
  onSettled(() => {
    take(requestedPage.get());
    return requestedPage.subscribe(take);
  });
  const { hub, services: { preferences } } = useApp();
  const endpoint = useValue(hub.endpointIdentity);
  const canImport = useValue(preferences.canImport);
  const error = useValue(preferences.error);
  const shown = () => resolvePage(page());
  let body!: HTMLElement;
  return <div class="settings-view"><div class="settings-band">
    <nav class="settings-nav" aria-label="Settings pages">
      <For each={settingsPages}>{(entry) =>
        <button type="button" class={{ "settings-subpage": !!entry.parent }}
          aria-current={shown().id === entry.id || (!entry.parent && shown().parent === entry.id) ? "page" : undefined}
          onClick={() => { newPreset.set(false); storageAgent.set(""); setPage(entry.id); body.scrollTop = 0; }}>{entry.label}</button>
      }</For>
    </nav>
    <article class="settings-page" ref={body}>
      <h2>{shown().parent ? `${settingsPages.find((entry) => entry.id === shown().parent)?.label} › ` : ""}{shown().label}</h2>
      <Status error={error()} />
      <Show when={canImport()}><ProfileImport /></Show>
      <Show when={{ entry: shown(), endpoint: endpoint() }} keyed>{({ entry }) => entry.component?.(newPreset, storageAgent)}</Show>
    </article>
  </div></div>;
}

function ProfileImport() {
  const { hub, services: { preferences } } = useApp();
  let revision = 0;
  onCleanup(() => { revision++; });
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const run = async (file?: File) => {
    const request = ++revision;
    const generation = hub.generation;
    const current = () => request === revision && generation === hub.generation;
    setBusy(true);
    setError("");
    try {
      if (file && file.size > 262_144) throw new Error("Choose a profile settings file smaller than 256 KB.");
      const text = await file?.text();
      if (current()) await preferences.importProfile(text);
    } catch (failure) {
      if (current()) setError(describeError(failure));
    } finally {
      if (request === revision) setBusy(false);
    }
  };
  return <section class="settings-import">
    <h3>Import RimWorld profile settings</h3>
    <div class="settings-actions">
      <Button disabled={busy()} onClick={() => void run()}>Import daemon profile</Button>
      <label>Upload settings file <input type="file" accept=".toml,.xml" disabled={busy()}
        onChange={(event) => {
          const file = event.currentTarget.files?.[0];
          if (file) void run(file);
        }} /></label>
    </div>
    <Status busy={busy()} error={error()} />
  </section>;
}
