//! Usage readouts and reset countdowns in the shared workspace shell.

import { createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { usageStyle } from "../../app/services/usageAppearance";
import { resetDeadline } from "../../app/services/usage";
import type { UsageWindow } from "../../protocol/gen/slopworld_pb";
import { useValue } from "../reactive";
import { JukeboxStatus } from "./JukeboxStatus";
import "./usage.css";

const dollars = new Intl.NumberFormat(undefined, { style: "currency", currency: "USD" });

function windowValue(spent: boolean, window?: UsageWindow): string {
  if (!window) return "—";
  if (window.unit === "usd" && window.amount !== undefined) {
    if (window.limit === undefined) return dollars.format(window.amount);
    const amount = spent ? window.amount : Math.max(0, window.limit - window.amount);
    return `${dollars.format(amount)} / ${dollars.format(window.limit)}`;
  }
  return `${Math.round(spent ? window.pct : Math.max(0, 100 - window.pct))}%`;
}

function remaining(deadline: number, now: number): string {
  const minutes = Math.max(0, Math.ceil((deadline - now) / 60_000));
  if (minutes === 0) return "Reset due";
  const hours = Math.floor(minutes / 60);
  const days = Math.floor(hours / 24);
  if (days) return `Resets in ${days}d ${hours % 24}h`;
  if (hours) return `Resets in ${hours}h ${minutes % 60}m`;
  return `Resets in ${minutes}m`;
}

export function UsageStatusbar() {
  const app = useApp();
  const { usage, preferences } = app.services;
  const layers = useValue(preferences.layers);
  const snapshot = useValue(usage.value);
  const error = useValue(usage.error);
  const status = useValue(usage.hub.status);
  const wallTime = Date.now();
  const startTime = performance.now();
  const [now, setNow] = createSignal(wallTime);
  onSettled(() => usage.retain());
  onSettled(() => {
    const tick = setInterval(() => setNow(wallTime + performance.now() - startTime), 15_000);
    return () => clearInterval(tick);
  });
  const rows = () => layers().device.statusbarUsage === false ? [] : (snapshot()?.rows ?? []).filter(({ poll }) => poll);
  return (
    <footer class="usage-statusbar" aria-label="Workspace status">
      <div class="usage-windows">
        <For each={rows()} keyed={(row) => row.key}>
          {(row) => {
            const reset = () => {
              const value = snapshot();
              return value ? resetDeadline(value, row()) : undefined;
            };
            const stale = () => row().stale || !!error() || status().kind !== "connected";
            const appearance = () => usageStyle(layers().device, row().key);
            return <div class={["usage-window", { stale: stale() }]} title={row().provider}>
              <span><Show when={appearance().icon}><span aria-hidden="true">{appearance().icon} </span></Show>{appearance().name || row().label}</span>
              <strong>{windowValue(layers().device.usageSpent === true, row().window)}</strong>
              <Show when={reset()}>{(deadline) => <span class="usage-detail">{remaining(deadline(), now())}</span>}</Show>
              <Show when={stale()}><span class="usage-detail">Stale</span></Show>
            </div>;
          }}
        </For>
      </div>
      <Show when={layers().device.statusbarBoard !== false}>
        <button class="topbar-button" type="button" onClick={() => app.commands.run("board.toggle")}>Board</button>
      </Show>
      <Show when={layers().device.statusbarJukebox !== false}><JukeboxStatus /></Show>
    </footer>
  );
}
