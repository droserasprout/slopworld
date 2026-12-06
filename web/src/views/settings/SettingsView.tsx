//! Settings pane: the grouped page list and the selected page.
//! Pages live in `pages/` and are listed in `pages.tsx`.

import { createSignal, For, onSettled, Show } from "solid-js";
import type { AppContext } from "../../app/context";
import { useApp } from "../../app/context";
import { Value } from "../../hub/value";
import { Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import { findView } from "../../workspace/layout";
import type { ViewDefinition } from "../registry";
import { type PageId, resolvePage, settingsPages } from "./pages";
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

/**
 * The top bar's gear: close Settings when it is the focused pane, else open it or
 * bring it forward. A Settings tab hidden behind a terminal is shown, not closed.
 */
export function toggleSettings(app: AppContext): void {
  const layout = app.workspace.layout.get();
  const settings = layout && findView(layout, "settings");
  if (settings && app.workspace.focused.get() === settings.id) app.workspace.close(settings.id);
  else openSettings(app);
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
  const {
    hub,
    services: { preferences },
  } = useApp();
  const endpoint = useValue(hub.endpointIdentity);
  const error = useValue(preferences.error);
  const shown = () => resolvePage(page());
  let body!: HTMLElement;
  return (
    <div class="settings-view">
      <div class="settings-band">
        <nav class="settings-nav" aria-label="Settings pages">
          <For each={settingsPages}>
            {(entry) => (
              <button
                type="button"
                class={{ "settings-subpage": !!entry.parent }}
                aria-current={
                  shown().id === entry.id || (!entry.parent && shown().parent === entry.id) ? "page" : undefined
                }
                onClick={() => {
                  newPreset.set(false);
                  storageAgent.set("");
                  setPage(entry.id);
                  body.scrollTop = 0;
                }}
              >
                {entry.label}
              </button>
            )}
          </For>
        </nav>
        <article class="settings-page" ref={body}>
          <h2>
            {shown().parent ? `${settingsPages.find((entry) => entry.id === shown().parent)?.label} › ` : ""}
            {shown().label}
          </h2>
          <Status error={error()} />
          <Show when={{ entry: shown(), endpoint: endpoint() }} keyed>
            {({ entry }) => entry.component?.(newPreset, storageAgent)}
          </Show>
        </article>
      </div>
    </div>
  );
}
