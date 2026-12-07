//! Sandbox switches: what every agent may reach, in three groups. Agents override them one by one.

import { For, onSettled, Show } from "solid-js";
import { useApp } from "../../../app/context";
import type { SandboxSwitch } from "../../../protocol/gen/slopworld_pb";
import { Checkbox, Status } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { type ConfigField, DaemonForm } from "../ConfigPage";
import { SettingRow } from "../controls";

export const switchGroups = [
  {
    id: "host",
    title: "Host access",
    note: "Each of these reaches your computer directly. With any one on, the agent is not sandboxed and the switches below stop mattering.",
  },
  { id: "accounts", title: "Your accounts", note: "Credentials for services outside this computer." },
  { id: "computer", title: "This computer", note: "Devices and files on this computer." },
] as const;

/** Protected whatever the switches say. */
const fixedProtections = [
  "SlopWorld's settings, records and tokens",
  "Other agents' private state and credentials",
  "Agent CLI logins and transcripts: each app sees only its own",
  "Host runtime sockets, except those a switch opens",
] as const;

const switchPath = (id: string) => `defaults.allow.${id}`;

export function SandboxAccessSettings() {
  const resource = useApp().services.launchCatalog.presets;
  const catalog = useValue(resource.value);
  onSettled(() => resource.retain());
  const switches = () => catalog()?.switches ?? [];
  const fields = (): readonly ConfigField[] =>
    switches().map((entry) => ({
      path: switchPath(entry.id),
      label: entry.label,
      kind: "boolean" as const,
      factoryValue: () => "false",
    }));
  return (
    <>
      <p class="settings-scope">
        Agents run on your whole computer, minus what is turned off here. Every switch allows something; all are off
        until you turn them on. An agent can override any switch in its editor.
      </p>
      <Show when={switches().length} fallback={<Status busy>Loading switches</Status>}>
        <DaemonForm
          id="sandbox-access"
          fields={fields()}
          body={(bind) => {
            const on = (entry: SandboxSwitch) => bind(switchPath(entry.id)).value() === "true";
            const hostOn = () => switches().filter((entry) => entry.group === "host" && on(entry));
            return (
              <>
                <Show when={hostOn().length}>
                  <Status
                    error={`Agents are not sandboxed: ${hostOn()
                      .map((entry) => entry.label)
                      .join(", ")} on.`}
                  />
                </Show>
                <For each={switchGroups}>
                  {(group) => (
                    <section
                      class={{ "switch-group": true, "switch-group-moot": group.id !== "host" && hostOn().length > 0 }}
                    >
                      <h3>{group.title}</h3>
                      <small class="field-hint">{group.note}</small>
                      <For each={switches().filter((entry) => entry.group === group.id)}>
                        {(entry) => {
                          const binding = bind(switchPath(entry.id));
                          return (
                            <SettingRow label={entry.label} hint={entry.allows} error={binding.error()}>
                              <Checkbox
                                bare
                                label={entry.label}
                                checked={() => binding.value() === "true"}
                                onChange={(next) => binding.edit(String(next))}
                              />
                            </SettingRow>
                          );
                        }}
                      </For>
                    </section>
                  )}
                </For>
                <section class="switch-group">
                  <h3>Always protected</h3>
                  <ul class="switch-fixed">
                    <For each={fixedProtections}>{(line) => <li>{line}</li>}</For>
                  </ul>
                  <small class="field-hint">
                    Not covered: files an agent can read may leave over the network, and a tool you run later may
                    execute what an agent wrote in a project.
                  </small>
                </section>
              </>
            );
          }}
        />
      </Show>
    </>
  );
}
