//! The status bar's daemon item: the SlopWorld mark, the daemon host and the
//! connection state. Hovering shows the details; a click opens the persona core's menu
//! above them, Reconnect and About.

import { useApp } from "../../app/context";
import { randomAdvice, randomTip } from "../../app/tips";
import type { ConnectionStatus } from "../../hub/hub";
import { toggleHelp } from "../../views/help/ShortcutHelpView";
import { openSettings } from "../../views/settings/SettingsView";
import { bubble, showHint } from "../kit/bubble";
import { type MenuItem, openMenuUnder } from "../kit/overlay";
import { useValue } from "../reactive";
import logo from "./slopworld.png";

export function connectionText(status: ConnectionStatus): string {
  switch (status.kind) {
    case "connected":
      return "connected";
    case "connecting":
      return "connecting…";
    case "offline":
      return `offline — ${status.reason}`;
    default:
      return status.kind;
  }
}

export function DaemonStatus() {
  const app = useApp();
  const status = useValue(app.hub.status);
  const health = useValue(app.hub.health);
  const host = () => health()?.hostname ?? "";
  const details = () =>
    [
      "SlopWorld",
      host() ? `Daemon: ${host()}` : "Daemon",
      health()?.version ? `slopd ${health()!.version}` : "",
      connectionText(status()),
    ]
      .filter(Boolean)
      .join("\n");
  const menu = (event: MouseEvent & { currentTarget: HTMLElement }) => {
    // The bubble stays where the menu was asked for.
    const at = { x: event.clientX, y: event.clientY };
    const items: MenuItem[] = [
      { label: "Hint", run: () => showHint(at, randomTip) },
      { label: "Advice", run: () => bubble.show(randomAdvice(), at) },
      { label: "Keyboard shortcuts", run: () => toggleHelp(app) },
      { label: "", separator: true },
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
    <button
      type="button"
      class="statusbar-daemon"
      title={details()}
      aria-label="Daemon status"
      aria-haspopup="menu"
      onClick={menu}
    >
      <img class="statusbar-mark" src={logo} alt="SlopWorld" />
      <span class="statusbar-host">{host()}</span>
      <span class={["status", status().kind]}>{connectionText(status())}</span>
    </button>
  );
}
