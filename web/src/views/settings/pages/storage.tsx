//! Storage: shallow inventory, deferred size reads, and private state actions.

import { createEffect, createSignal, onCleanup, onSettled, Show } from "solid-js";
import { useApp } from "../../../app/context";
import { Resource } from "../../../hub/resource";
import type { Value } from "../../../hub/value";
import { formatLocal } from "../../../platform/locale";
import type { StoredState } from "../../../protocol/gen/slopworld_pb";
import { describeError } from "../../../protocol/wire";
import { Button, Status } from "../../../ui/kit/Fields";
import { confirmDialog } from "../../../ui/kit/prompts";
import { type Column, Table } from "../../../ui/kit/Table";
import { useValue } from "../../../ui/reactive";
import { showCodeList } from "../../browse/codeScreen";

function humanSize(bytes: bigint): string {
  let amount = Number(bytes);
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let unit = 0;
  while (amount >= 1024 && unit < units.length - 1) {
    amount /= 1024;
    unit++;
  }
  return `${amount.toLocaleString(undefined, { maximumFractionDigits: unit ? 1 : 0 })} ${units[unit]}`;
}

export function StorageSettings(props: { agent: Value<string> }) {
  const agent = useValue(props.agent);
  let section!: HTMLElement;
  const app = useApp();
  const {
    hub,
    services: { preferences },
  } = app;
  const storage = new Resource(hub, { load: (hub) => hub.call("state", "GET", { query: { sizes: false } }) });
  const size = new Resource(hub, { load: (hub) => hub.call("state", "GET", { query: { sizes: true } }) });
  const value = useValue(storage.value);
  const measured = useValue(size.value);
  const busy = useValue(storage.loading);
  const measuring = useValue(size.loading);
  const error = useValue(storage.error);
  const sizeError = useValue(size.error);
  const status = useValue(hub.status);
  const layers = useValue(preferences.layers);
  const [working, setWorking] = createSignal(false);
  const [failure, setFailure] = createSignal("");
  let revision = 0;
  onCleanup(() => {
    revision++;
  });
  const refresh = () => Promise.all([storage.refresh(), size.refresh()]);
  const bytes = (entry: StoredState) => {
    const match = measured()?.entries.find(
      (item) =>
        item.kind === entry.kind &&
        item.key === entry.key &&
        item.path === entry.path &&
        item.modified === entry.modified,
    );
    return match ? humanSize(match.bytes) : measuring() ? "Calculating…" : "Size unavailable";
  };
  onSettled(() => {
    const release = storage.retain();
    const releaseSizes = size.retain();
    return () => {
      release();
      releaseSizes();
    };
  });
  const unavailable = () => working() || status().kind !== "connected";
  const mutate = async (run: () => Promise<{ ok: boolean }>, changesSessions = false) => {
    if (unavailable()) return;
    const request = ++revision;
    const generation = hub.generation;
    const current = () => request === revision && generation === hub.generation;
    setWorking(true);
    setFailure("");
    try {
      if (!(await run()).ok) throw new Error("The daemon did not apply the storage change.");
      if (!current()) return;
      await Promise.all([refresh(), changesSessions ? hub.refreshSessions(generation) : undefined]);
    } catch (error) {
      if (current()) setFailure(describeError(error));
    } finally {
      if (request === revision) setWorking(false);
    }
  };
  const confirm = (message: string, run: () => void) => {
    const generation = hub.generation;
    confirmDialog(
      message,
      () => {
        if (generation === hub.generation) run();
      },
      true,
    );
  };
  const selected = () => value()?.entries.find((entry) => entry.kind === "active" && entry.session === agent());
  createEffect(selected, (entry) => {
    if (entry) section?.querySelector(".storage-selected")?.scrollIntoView({ block: "nearest" });
  });
  const columns: readonly Column<StoredState>[] = [
    {
      label: "Private state and caches",
      cell: (entry) => (
        <div class="table-stack">
          <div>
            <strong class={{ "storage-selected": !!agent() && entry === selected() }}>
              {entry.session ?? entry.key}
            </strong>{" "}
            <span class="muted">{entry.kind}</span>
          </div>
          <div class="settings-path" title={entry.path}>
            {entry.path}
            <Show when={entry.modified > 0n}>
              {" · "}
              <time>{formatLocal(new Date(Number(entry.modified) * 1000), layers().device)}</time>
            </Show>
          </div>
        </div>
      ),
    },
    { label: "Size", width: 130, cell: bytes },
    {
      label: "Actions",
      width: 220,
      cell: (entry) => (
        <div class="settings-actions">
          <Button
            disabled={unavailable() || !entry.path}
            onClick={() => {
              // Files shows the folder as its only root.
              app.services.files.focusStorage(entry.path, entry.project ?? entry.session ?? entry.key);
              showCodeList(app);
            }}
          >
            Explore
          </Button>
          <Show when={entry.kind === "active" && entry.session}>
            {(session) => (
              <Button
                disabled={unavailable()}
                kind="danger"
                onClick={() =>
                  confirm(
                    `Reset private state for ${session()}? The daemon stops the session and moves its state to trash.`,
                    () =>
                      // The sessions service refreshes the session list itself.
                      void mutate(async () => {
                        const view = app.services.sessions.find(session());
                        if (!view) throw new Error(`${session()} is no longer a session. Refresh the list.`);
                        await app.services.sessions.resetState(view);
                        return { ok: true };
                      }),
                  )
                }
              >
                Reset
              </Button>
            )}
          </Show>
          <Show when={entry.kind === "trash" && entry.session}>
            <Button
              disabled={unavailable()}
              onClick={() =>
                void mutate(() => hub.call("stateTrashRestore", "POST", { params: { key: entry.key } }), true)
              }
            >
              Restore
            </Button>
          </Show>
          <Show when={entry.kind === "trash" || entry.kind === "orphan"}>
            <Button
              disabled={unavailable()}
              kind="danger"
              onClick={() =>
                confirm(
                  `Permanently delete private state for ${entry.session ?? entry.key}?`,
                  () =>
                    void mutate(() =>
                      hub.call("stateItem", "DELETE", { params: { kind: entry.kind, key: entry.key } }),
                    ),
                )
              }
            >
              Delete
            </Button>
          </Show>
        </div>
      ),
    },
  ];
  return (
    <section ref={section} class="settings-group">
      <div class="settings-actions">
        <Button disabled={unavailable()} onClick={() => void refresh()}>
          Refresh
        </Button>
        <Button
          kind="danger"
          disabled={unavailable() || !value()?.entries.some(({ kind }) => kind === "trash")}
          onClick={() =>
            confirm(
              "Permanently delete all private state in trash?",
              () => void mutate(() => hub.call("stateTrash", "DELETE")),
            )
          }
        >
          Empty trash
        </Button>
      </div>
      <Status
        busy={busy() || measuring() || working()}
        error={
          failure() ||
          error() ||
          sizeError() ||
          (agent() && value() && !selected() ? `Private storage for '${agent()}' is unavailable.` : undefined)
        }
      >
        {status().kind !== "connected" ? "Waiting for the daemon" : measuring() ? "Calculating sizes…" : undefined}
      </Status>
      <Table
        rows={value()?.entries ?? []}
        columns={columns}
        empty={busy() ? "Loading inventory…" : "No stored state."}
      />
    </section>
  );
}
