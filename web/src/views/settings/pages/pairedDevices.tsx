//! General › Paired devices: browsers holding a session with this daemon, and revoking one.

import { createSignal, onCleanup, onSettled } from "solid-js";
import { useApp } from "../../../app/context";
import { Resource } from "../../../hub/resource";
import { formatLocal } from "../../../platform/locale";
import type { BrowserSession } from "../../../protocol/gen/slopworld_pb";
import { describeError } from "../../../protocol/wire";
import { Button, Status } from "../../../ui/kit/Fields";
import { confirmDialog } from "../../../ui/kit/prompts";
import { type Column, Table } from "../../../ui/kit/Table";
import { useValue } from "../../../ui/reactive";
import { Group } from "../controls";

// Most specific first: Edge and Opera also say Chrome, every one says Safari, and
// Android says Linux.
const BROWSERS = [
  ["Edg/", "Edge"],
  ["OPR/", "Opera"],
  ["Firefox/", "Firefox"],
  ["Chrome/", "Chrome"],
  ["Safari/", "Safari"],
] as const;
const SYSTEMS = [
  ["Android", "Android"],
  ["iPhone", "iPhone"],
  ["iPad", "iPad"],
  ["Windows", "Windows"],
  ["Mac OS X", "macOS"],
  ["CrOS", "ChromeOS"],
  ["Linux", "Linux"],
] as const;

/** A short name for a session label, which is the pairing browser's User-Agent. */
export function deviceName(label: string): string {
  const named = (table: readonly (readonly [string, string])[]) => table.find(([mark]) => label.includes(mark))?.[1];
  const browser = named(BROWSERS);
  const system = named(SYSTEMS);
  if (!browser) return label || "Browser";
  return system ? `${browser} on ${system}` : browser;
}

export function PairedDevices() {
  const {
    hub,
    services: { preferences },
  } = useApp();
  const sessions = new Resource(hub, { load: (hub) => hub.call("webSessions", "GET") });
  const value = useValue(sessions.value);
  const busy = useValue(sessions.loading);
  const error = useValue(sessions.error);
  const status = useValue(hub.status);
  const layers = useValue(preferences.layers);
  const [working, setWorking] = createSignal(false);
  const [failure, setFailure] = createSignal("");
  let disposed = false;
  onCleanup(() => {
    disposed = true;
  });
  onSettled(() => sessions.retain());

  const revoke = async (id: string) => {
    const generation = hub.generation;
    setWorking(true);
    setFailure("");
    try {
      await hub.call("webSession", "DELETE", { params: { id } });
      if (!disposed && generation === hub.generation) await sessions.refresh();
    } catch (error) {
      if (!disposed && generation === hub.generation) setFailure(describeError(error));
    } finally {
      if (!disposed) setWorking(false);
    }
  };
  const columns: readonly Column<BrowserSession>[] = [
    {
      label: "Browser",
      cell: (session) => (
        <span title={session.label}>
          {deviceName(session.label)}
          {session.current ? " (this browser)" : ""}
        </span>
      ),
    },
    {
      label: "Paired",
      width: 170,
      cell: (session) => <time>{formatLocal(new Date(Number(session.createdMs)), layers().device)}</time>,
    },
    {
      label: "",
      width: 100,
      cell: (session) => (
        <Button
          kind="danger"
          disabled={working() || status().kind !== "connected"}
          onClick={() => {
            const generation = hub.generation;
            confirmDialog(
              session.current
                ? "Revoke this browser? It disconnects at once, and pairing again needs a new code from slopctl web pair on the daemon's host."
                : `Revoke ${deviceName(session.label)}? That browser must pair again to reconnect.`,
              () => {
                if (generation === hub.generation) void revoke(session.id);
              },
              true,
            );
          }}
        >
          Revoke
        </Button>
      ),
    },
  ];
  return (
    <Group title="Paired devices" scope="daemon">
      <Status busy={busy() && !value()} error={failure() || error()} />
      <Table
        columns={columns}
        rows={value()?.sessions ?? []}
        key={(session) => session.id}
        empty="No browsers are paired. Run slopctl web pair on the daemon's host to pair one."
      />
    </Group>
  );
}
