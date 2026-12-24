//! Settings pane: the grouped page list and the selected page.
//! Pages live in `pages/` and are listed in `pages.tsx`.

import { createEffect, createMemo, createSignal, For, onCleanup, onSettled, Show } from "solid-js";
import type { AppContext } from "../../app/context";
import { useApp } from "../../app/context";
import { Value } from "../../hub/value";
import { Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import { findView } from "../../workspace/layout";
import type { ViewDefinition } from "../registry";
import { type PageId, resolvePage, settingsPages } from "./pages";
import { findTarget, type SearchResult, searchSettings } from "./search";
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
  /** A group title or setting label to scroll to and highlight. */
  target?: string;
}

const requestedPage = new Value<PageRequest | undefined>(undefined);
/** Bumped to move focus into the open Settings pane's search box. */
const searchRequests = new Value(0);

export function openSettings(app: AppContext, page?: PageId, newPreset = false, target?: string): void {
  if (page) requestedPage.set({ page, newPreset, target });
  app.workspace.open("settings", {}, { reuseBy: [] });
}

/** Whether the focused pane is Settings. */
export function settingsFocused(app: AppContext): boolean {
  const layout = app.workspace.layout.get();
  const settings = layout && findView(layout, "settings");
  return !!settings && app.workspace.focused.get() === settings.id;
}

/** Alt+F in Settings: focus its search box. */
export function focusSettingsSearch(): void {
  searchRequests.set(searchRequests.get() + 1);
}

/** The gear: close Settings when focused, else open it or bring it forward. */
export function toggleSettings(app: AppContext): void {
  const layout = app.workspace.layout.get();
  const settings = layout && findView(layout, "settings");
  if (settings && settingsFocused(app)) app.workspace.close(settings.id);
  else openSettings(app);
}

export function openAgentStorage(app: AppContext, agent: string): void {
  requestedPage.set({ page: "storage", newPreset: false, agent });
  app.workspace.open("settings", {}, { reuseBy: [] });
}

/** How long a jump waits for a page that loads its rows from the daemon. */
const targetWaitMs = 3000;

function SettingsView() {
  const [page, setPage] = createSignal<PageId>("interface");
  const [query, setQuery] = createSignal("");
  const [active, setActive] = createSignal(0);
  const results = createMemo(() => searchSettings(settingsPages, query()));
  const newPreset = new Value(false);
  const storageAgent = new Value("");
  let nav!: HTMLElement;
  let body!: HTMLElement;
  let search!: HTMLInputElement;
  let seek: { cancel: () => void } | undefined;
  onCleanup(() => seek?.cancel());

  /** Scroll to `label` once the page shows it, then flash it. */
  const reveal = (label: string | undefined) => {
    seek?.cancel();
    seek = undefined;
    if (!label) return;
    const until = performance.now() + targetWaitMs;
    let frame = 0;
    const look = () => {
      const target = findTarget(body, label);
      if (target) {
        target.scrollIntoView({ block: "center" });
        target.classList.remove("settings-flash");
        void target.offsetWidth;
        target.classList.add("settings-flash");
        target.addEventListener("animationend", () => target.classList.remove("settings-flash"), { once: true });
      } else if (performance.now() < until) frame = requestAnimationFrame(look);
    };
    frame = requestAnimationFrame(look);
    seek = { cancel: () => cancelAnimationFrame(frame) };
  };
  const show = (id: PageId, target?: string) => {
    newPreset.set(false);
    storageAgent.set("");
    setPage(id);
    body.scrollTop = 0;
    reveal(target);
  };
  const take = (request: PageRequest | undefined) => {
    if (!request) return;
    requestedPage.set(undefined);
    storageAgent.set(request.agent ?? "");
    setPage(request.page);
    newPreset.set(request.newPreset);
    reveal(request.target);
  };
  onSettled(() => {
    take(requestedPage.get());
    return requestedPage.subscribe(take);
  });
  onSettled(() =>
    searchRequests.subscribe(() => {
      search.focus();
      search.select();
    }),
  );
  const {
    hub,
    services: { preferences },
  } = useApp();
  const endpoint = useValue(hub.endpointIdentity);
  const error = useValue(preferences.error);
  const shown = () => resolvePage(page());
  createEffect(
    () => ({ page: shown().id, listed: !query() }),
    ({ listed }) => {
      if (!listed) return;
      requestAnimationFrame(() =>
        nav?.querySelector('[aria-current="page"]')?.scrollIntoView({ block: "nearest", inline: "center" }),
      );
    },
  );
  const open = (result: SearchResult<PageId>) => {
    // In a narrow pane the results cover the page: put them and the soft keyboard away.
    if (!body.getClientRects().length) {
      setQuery("");
      search.blur();
    }
    show(result.page, result.target);
  };
  const onSearchKey = (event: KeyboardEvent) => {
    const count = results().length;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (!count) return;
      event.preventDefault();
      setActive((index) => (index + (event.key === "ArrowDown" ? 1 : count - 1)) % count);
    } else if (event.key === "Enter") {
      const result = results()[active()];
      if (result) open(result);
    } else if (event.key === "Escape" && query()) {
      event.preventDefault();
      event.stopPropagation();
      setQuery("");
    }
  };
  return (
    <div class="settings-view">
      <div class="settings-band">
        <nav ref={nav} class={["settings-nav", { searching: !!query() }]} aria-label="Settings pages">
          <input
            ref={search}
            class="input settings-search"
            type="search"
            placeholder="Search settings"
            aria-label="Search settings"
            aria-controls="settings-search-results"
            aria-activedescendant={query() && results().length ? `settings-result-${active()}` : undefined}
            value={query()}
            onInput={(event) => {
              setQuery(event.currentTarget.value);
              setActive(0);
            }}
            onKeyDown={onSearchKey}
          />
          <Show
            when={query()}
            fallback={
              <div class="settings-pages">
                <For each={settingsPages}>
                  {(entry) => (
                    <button
                      type="button"
                      class={{ "settings-subpage": !!entry.parent, "settings-category": !entry.component }}
                      aria-current={shown().id === entry.id ? "page" : shown().parent === entry.id ? "true" : undefined}
                      onClick={() => show(entry.id)}
                    >
                      {entry.label}
                    </button>
                  )}
                </For>
              </div>
            }
          >
            <div
              id="settings-search-results"
              class="settings-search-results"
              role="listbox"
              aria-label="Matching settings"
            >
              <For each={results()} fallback={<p class="settings-no-results">No matching settings</p>}>
                {(result, index) => (
                  <button
                    type="button"
                    id={`settings-result-${index()}`}
                    role="option"
                    tabindex={-1}
                    aria-selected={index() === active() ? "true" : "false"}
                    onMouseMove={() => setActive(index())}
                    onClick={() => open(result)}
                  >
                    <span class="settings-result-label">{result.label}</span>
                    <small class="settings-result-path">{result.path}</small>
                  </button>
                )}
              </For>
            </div>
          </Show>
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
