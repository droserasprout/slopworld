//! The daemon in the top bar, and in the agent list on a narrow screen: the SlopWorld mark,
//! its host and the connection as a dot. A lost connection says so and offers Reconnect.
//! Hovering shows the details; a click opens the persona core's menu, Reconnect and About.
//! A newer client build (`app/bundleUpdates.ts`) marks the chip and heads the menu with Reload.

import { Show } from "solid-js";
import { clientUpdate } from "../../app/bundleUpdates";
import { useApp } from "../../app/context";
import { randomTip } from "../../app/tips";
import type { ConnectionStatus } from "../../hub/hub";
import { toggleHelp } from "../../views/help/ShortcutHelpView";
import { openSettings } from "../../views/settings/SettingsView";
import { showHint } from "../kit/bubble";
import { type MenuItem, menuGroups, openMenuUnder } from "../kit/overlay";
import { useValue } from "../reactive";
import "./topbar.css";
import logo from "./slopworld.png";

function connectionText(status: ConnectionStatus): string {
  switch (status.kind) {
    case "connected":
      return "connected";
    case "connecting":
      return "connecting…";
    case "offline":
      return `offline — ${status.reason}`;
    case "unpaired":
      return "not paired";
    default:
      return status.kind;
  }
}

export function HostChip() {
  const app = useApp();
  const status = useValue(app.hub.status);
  const health = useValue(app.hub.health);
  const update = useValue(clientUpdate);
  const host = () => health()?.hostname ?? "";
  const details = () =>
    [
      "SlopWorld",
      host() ? `Daemon: ${host()}` : "Daemon",
      health()?.version ? `slopd ${health()!.version}` : "",
      connectionText(status()),
      update() ? "Update available" : "",
    ]
      .filter(Boolean)
      .join("\n");
  const reconnect = () => app.commands.run("daemon.reconnect");
  const menu = (event: MouseEvent & { currentTarget: HTMLElement }) => {
    // The bubble stays where the menu was asked for.
    const at = { x: event.clientX, y: event.clientY };
    const facts: MenuItem[] = [
      { label: "Daemon", detail: host() || "unknown", disabled: true },
      ...(health()?.version ? [{ label: "Version", detail: `slopd ${health()!.version}`, disabled: true }] : []),
      { label: "Connection", detail: connectionText(status()), disabled: true },
    ];
    openMenuUnder(
      event.currentTarget,
      menuGroups(
        update()
          ? [
              {
                label: "Update available · Reload",
                tip: "A newer build of the web client is available",
                run: () => location.reload(),
              },
            ]
          : [],
        [
          { label: "Hint", run: () => showHint(at, randomTip) },
          { label: "Keyboard shortcuts", run: () => toggleHelp(app) },
        ],
        facts,
        [
          { label: "Reconnect", run: reconnect },
          { label: "About", run: () => openSettings(app, "about") },
        ],
      ),
    );
  };
  return (
    <div class={["host-chip", status().kind]}>
      <button
        type="button"
        class="host-chip-button"
        title={details()}
        aria-label={update() ? "Daemon status, update available" : "Daemon status"}
        aria-haspopup="menu"
        onClick={menu}
      >
        <span class={["host-mark", { update: update() }]}>
          <img src={logo} alt="SlopWorld" />
        </span>
        <span class="host-name">{host()}</span>
        <span class={["status", status().kind]}>{connectionText(status())}</span>
      </button>
      <Show when={status().kind === "offline"}>
        <button type="button" class="host-reconnect" onClick={reconnect}>
          Reconnect
        </button>
      </Show>
    </div>
  );
}
