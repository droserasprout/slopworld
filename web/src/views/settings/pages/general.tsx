//! General: connection, locale, how files are followed, your avatar, exit preferences, the raw daemon config editor and paired browsers.

import { createEffect, onSettled, Show } from "solid-js";
import { useApp } from "../../../app/context";
import { formatLocal, timeZones } from "../../../platform/locale";
import { Button, Status } from "../../../ui/kit/Fields";
import { openDialog } from "../../../ui/kit/overlay";
import { useValue } from "../../../ui/reactive";
import { DraftEditor, daemonSettings } from "../ConfigPage";
import { controls, Group, options } from "../controls";
import { Draft } from "../draft";
import { HostAvatarSettings } from "./hostAvatar";
import { PairedDevices } from "./pairedDevices";

const configText = [{ path: "text", label: "config.toml", kind: "text" }] as const;
const zoneChoices = [
  { value: "auto", label: "Auto" },
  { value: "UTC", label: "UTC" },
  ...timeZones()
    .filter((zone) => zone !== "UTC")
    .map((zone) => ({ value: zone, label: zone })),
];

export function GeneralSettings() {
  const { hub } = useApp();
  const status = useValue(hub.status);
  const health = useValue(hub.health);
  const c = controls();
  return (
    <>
      <section class="settings-group settings-connection">
        <h3>Connection</h3>
        <dl>
          <dt>Daemon</dt>
          <dd>
            <span class={["connection-state", status().kind]}>{status().kind}</span>
            <Show when={health()?.version}>
              {" "}
              · slopd {health()?.version} · {health()?.hostname} · protocol {health()?.protocolVersion}
            </Show>
          </dd>
          <dt>Client</dt>
          <dd>
            SlopWorld {__CLIENT_VERSION__} · {hub.transport.kind === "tauri" ? "desktop" : "browser"}
          </dd>
        </dl>
      </section>
      <Group title="Locale" scope="device">
        {c.select("device", "timeZone", "Time zone", () => zoneChoices, "auto")}
        {c.select(
          "device",
          "timeFormat",
          "Time format",
          options(["24-hour", "24-hour"], ["12-hour", "12-hour"]),
          "24-hour",
        )}
        {c.select(
          "device",
          "dateFormat",
          "Date format",
          options(["yyyy-MM-dd", "YYYY-MM-DD"], ["dd/MM/yyyy", "DD/MM/YYYY"], ["MM/dd/yyyy", "MM/DD/YYYY"]),
          "yyyy-MM-dd",
        )}
        <output>
          {formatLocal(new Date(), {
            timeZone: c.read("device", "timeZone"),
            timeFormat: c.read("device", "timeFormat"),
            dateFormat: c.read("device", "dateFormat"),
          })}
        </output>
      </Group>
      <Group title="Files and Git" scope="device">
        {c.check(
          "device",
          "watchFiles",
          "Watch for changes",
          true,
          "Off, Files, Git and open readers check for changes every few seconds.",
        )}
      </Group>
      <HostAvatarSettings />
      <Group title="Configuration" scope="daemon">
        <Button onClick={openConfigWindow}>Edit config.toml</Button>
      </Group>
      <PairedDevices />
    </>
  );
}

/** Configuration: Edit config.toml. */
export function openConfigWindow(): void {
  openDialog("Edit config.toml", () => <ConfigWindow />, { wide: true, resizable: true });
}

function ConfigWindow() {
  const { hub } = useApp();
  const state = daemonSettings(hub);
  const config = useValue(state.config.value);
  const busy = useValue(state.config.loading);
  const error = useValue(state.config.error);
  const status = useValue(hub.status);
  const draft = new Draft();
  onSettled(() => state.config.retain());
  onSettled(() => hub.endpointIdentity.subscribe(() => draft.reset()));
  createEffect(config, (reply) => {
    if (reply) draft.load({ text: reply.text });
  });
  return (
    <>
      <p class="settings-path">{config()?.path}</p>
      <Status busy={busy()} error={error()} />
      <DraftEditor
        hub={hub}
        draft={draft}
        fields={configText}
        connected={() => status().kind === "connected"}
        loaded={() => !!config()}
        save={async ({ text = "" }) => {
          const generation = hub.generation;
          await hub.call("config", "PUT", { body: { text } });
          if (generation === hub.generation) void hub.refreshSessions();
        }}
        reload={() => state.config.refresh()}
      />
    </>
  );
}
