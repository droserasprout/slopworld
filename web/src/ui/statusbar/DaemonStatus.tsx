//! The status bar's daemon item: the SlopWorld mark, the daemon host and the
//! connection state. Hovering shows the details; a click opens them as a menu with
//! Reconnect and About.

import { useApp } from "../../app/context";
import type { ConnectionStatus } from "../../hub/hub";
import { openSettings } from "../../views/settings/SettingsView";
import { openMenuUnder, type MenuItem } from "../kit/overlay";
import { useValue } from "../reactive";
import logo from "./slopworld.png";

export function connectionText(status: ConnectionStatus): string {
  switch (status.kind) {
    case "connected": return "connected";
    case "connecting": return "connecting…";
    case "offline": return `offline — ${status.reason}`;
    default: return status.kind;
  }
}

export function DaemonStatus() {
  const app = useApp();
  const status = useValue(app.hub.status);
  const health = useValue(app.hub.health);
  const host = () => health()?.hostname ?? "";
  const details = () => [
    "SlopWorld",
    host() ? `Daemon: ${host()}` : "Daemon",
    health()?.version ? `slopd ${health()!.version}` : "",
    connectionText(status()),
  ].filter(Boolean).join("\n");
  const menu = (event: MouseEvent & { currentTarget: HTMLElement }) => {
    const items: MenuItem[] = [
      { label: "Daemon", detail: host() || "unknown", disabled: true },
      ...(health()?.version ? [{ label: "Version", detail: `slopd ${health()!.version}`, disabled: true }] : []),
      { label: "Connection", detail: connectionText(status()), disabled: true },
      { label: "", separator: true },
      { label: "Reconnect", run: () => app.commands.run("daemon.reconnect") },
      { label: "About", run: () => openSettings(app, "about") },
    ];
    openMenuUnder(event.currentTarget, items);
  };
  return (
    <button type="button" class="statusbar-daemon" title={details()} aria-label="Daemon status" aria-haspopup="menu" onClick={menu}>
      <img class="statusbar-mark" src={logo} alt="SlopWorld" />
      <span class="statusbar-host">{host()}</span>
      <span class={["status", status().kind]}>{connectionText(status())}</span>
    </button>
  );
}
