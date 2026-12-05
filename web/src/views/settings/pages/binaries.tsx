//! Binaries: PATH discovery in the process that uses each command.

import { invoke } from "@tauri-apps/api/core";
import { createEffect, createSignal, For, onCleanup, onSettled } from "solid-js";
import { useApp } from "../../../app/context";
import { Resource } from "../../../hub/resource";
import { describeError } from "../../../protocol/wire";
import { Button, Status } from "../../../ui/kit/Fields";
import { type Column, Table } from "../../../ui/kit/Selector";
import { useValue } from "../../../ui/reactive";
import { type BinarySpec, binaryInventory, binaryPaths } from "../binaryDiscovery";

const groups = [...new Set(binaryInventory.map(({ group }) => group))];
export function BinariesSettings() {
  const { hub } = useApp();
  const resource = new Resource(hub, { load: (hub) => hub.call("whereis", "GET") });
  const value = useValue(resource.value);
  const busy = useValue(resource.loading);
  const error = useValue(resource.error);
  const status = useValue(hub.status);
  const desktop = hub.transport.kind === "tauri";
  const [local, setLocal] = createSignal<Map<string, string>>();
  const [localBusy, setLocalBusy] = createSignal(false);
  const [localError, setLocalError] = createSignal("");
  const daemon = () => (value() ? binaryPaths(value()!.binaries) : undefined);
  let revision = 0;
  onCleanup(() => {
    revision++;
  });
  const scanLocal = async () => {
    if (!desktop) return;
    const request = ++revision;
    setLocalBusy(true);
    setLocalError("");
    try {
      const paths = await invoke<{ name: string; path: string }[]>("window_find_binaries", {
        names: binaryInventory.filter(({ environment }) => environment === "desktop").map(({ name }) => name),
      });
      if (request === revision) setLocal(binaryPaths(paths));
    } catch (failure) {
      if (request === revision) setLocalError(describeError(failure));
    } finally {
      if (request === revision) setLocalBusy(false);
    }
  };
  onSettled(() => resource.retain());
  createEffect(
    () => desktop,
    () => {
      void scanLocal();
    },
  );
  const path = (row: BinarySpec) => {
    if (row.environment === "desktop" && !desktop) return "Available in the desktop app";
    const paths = row.environment === "desktop" ? local() : daemon();
    if (!paths) return (row.environment === "desktop" ? localBusy() : busy()) ? "Checking PATH…" : "Unavailable";
    const located = paths.get(row.name.toLowerCase());
    return located === "" ? "Missing from PATH" : (located ?? "Unavailable");
  };
  const columns: readonly Column<BinarySpec>[] = [
    { label: "Binary", cell: (row) => row.name },
    { label: "Use", cell: (row) => row.use },
    { label: "Path", cell: (row) => <span class="settings-path">{path(row)}</span> },
  ];
  return (
    <div class="settings-group">
      <div class="settings-actions">
        <Button
          disabled={busy() || localBusy() || (!desktop && status().kind !== "connected")}
          onClick={() => {
            void scanLocal();
            void resource.refresh();
          }}
        >
          Refresh
        </Button>
      </div>
      <Status busy={busy() || localBusy()} error={error() || localError()} />
      <For each={groups}>
        {(group) => (
          <>
            <h3>{group}</h3>
            <Table rows={binaryInventory.filter((row) => row.group === group)} columns={columns} />
          </>
        )}
      </For>
    </div>
  );
}
