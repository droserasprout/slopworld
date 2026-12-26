//! Sandbox switches: what every agent may reach, in three groups. Agents override them one by one.

import { For, onSettled, Show } from "solid-js";
import { useApp } from "../../../app/context";
import type { SandboxPreset, SandboxSwitch } from "../../../protocol/gen/slopworld_pb";
import { Button, Checkbox, Status } from "../../../ui/kit/Fields";
import { openDialog } from "../../../ui/kit/overlay";
import { useValue } from "../../../ui/reactive";
import { type ConfigField, DaemonForm } from "../ConfigPage";
import { SettingRow } from "../controls";

export const switchGroups = [
  {
    id: "host",
    title: "Host access",
    note: "Each of these reaches your computer directly: with one on, an agent can run commands outside the sandbox when it means to (systemd-run, docker run, ssh to this machine). The switches below still apply to everything else it does.",
  },
  { id: "accounts", title: "Your accounts", note: "Credentials for services outside this computer." },
  { id: "computer", title: "This computer", note: "Devices and files on this computer." },
] as const;

/** Protected whatever the switches say. */
const fixedProtections = [
  "SlopWorld's settings, records and tokens",
  "Other agents' private state and credentials",
  "Agent CLI logins and transcripts: each app sees only its own",
  "Other projects' checkouts and worktrees",
  "Host runtime sockets, except those a switch opens",
] as const;

const switchPath = (id: string) => `defaults.allow.${id}`;

/** A switch the config does not name is off, so ticking and unticking it is no change. */
export function switchFields(switches: readonly SandboxSwitch[]): readonly ConfigField[] {
  return switches.map(({ id, label }) => ({
    path: switchPath(id),
    label,
    kind: "boolean",
    factoryValue: () => "false",
    read: (config) => String(config.defaults?.allow[id] === true),
  }));
}

/** Presets only switches apply: app and agent lists naming them are ignored by the daemon. */
export function switchOwned(switches: readonly SandboxSwitch[], catalog: readonly SandboxPreset[]): Set<string> {
  const owned = new Set<string>();
  const pending = switches.flatMap((entry) => [...entry.off, ...entry.on]);
  for (let name = pending.pop(); name !== undefined; name = pending.pop()) {
    if (owned.has(name)) continue;
    owned.add(name);
    pending.push(...(catalog.find((preset) => preset.name === name)?.requires ?? []));
  }
  return owned;
}

/** The presets among these (and what they require) that reach the host, as the daemon applies them. */
export function hostControlPresets(
  names: readonly string[],
  catalog: readonly SandboxPreset[],
  owned: ReadonlySet<string>,
): SandboxPreset[] {
  const found: SandboxPreset[] = [];
  const seen = new Set<string>();
  const pending = [...names];
  for (let name = pending.pop(); name !== undefined; name = pending.pop()) {
    if (seen.has(name) || owned.has(name)) continue;
    seen.add(name);
    const preset = catalog.find((entry) => entry.name === name);
    if (!preset) continue;
    if (preset.warningLevel === "host_control" || preset.tmux || preset.daemonConfig) found.push(preset);
    pending.push(...preset.requires);
  }
  return found;
}

const ruleLists = [
  ["hide", "Hidden paths"],
  ["hideEnv", "Hidden variables"],
  ["ro", "Read-only paths"],
  ["rw", "Writable paths"],
  ["dev", "Devices"],
  ["private", "Private copy per agent"],
  ["env", "Variables passed through"],
] as const;

/** One preset's rules, then those of the presets it requires. */
function PresetRules(props: { name: string; catalog: readonly SandboxPreset[]; seen?: Set<string> }) {
  const seen = props.seen ?? new Set<string>();
  seen.add(props.name);
  const preset = () => props.catalog.find((entry) => entry.name === props.name);
  return (
    <Show when={preset()} fallback={<p class="switch-rules-missing">Preset {props.name} is missing.</p>}>
      {(found) => (
        <div class="switch-rules">
          <h4>
            {props.name}
            <small> — {found().description}</small>
          </h4>
          <dl>
            <For each={ruleLists.filter(([key]) => found()[key].length)}>
              {([key, label]) => (
                <>
                  <dt>{label}</dt>
                  <dd>
                    <For each={found()[key]}>{(rule) => <code>{rule}</code>}</For>
                  </dd>
                </>
              )}
            </For>
            <Show when={Object.keys(found().setenv).length}>
              <dt>Variables set</dt>
              <dd>
                <For each={Object.entries(found().setenv)}>
                  {([key, value]) => (
                    <code>
                      {key}={value}
                    </code>
                  )}
                </For>
              </dd>
            </Show>
            <Show when={found().tmux}>
              <dt>tmux</dt>
              <dd>The daemon's tmux server: every agent and host shell</dd>
            </Show>
            <Show when={found().daemonConfig}>
              <dt>Daemon</dt>
              <dd>The daemon's settings file and root credential</dd>
            </Show>
            <Show when={found().escapes}>
              <dt>Warning</dt>
              <dd>{found().escapes}</dd>
            </Show>
          </dl>
          <For each={found().requires.filter((name) => !seen.has(name))}>
            {(name) => <PresetRules name={name} catalog={props.catalog} seen={seen} />}
          </For>
        </div>
      )}
    </Show>
  );
}

function SwitchHelp(props: { entry: SandboxSwitch; catalog: readonly SandboxPreset[] }) {
  // SlopWorld control has no preset: the daemon gives the agent's own token a role.
  const sandboxed = () => props.entry.off.length + props.entry.on.length > 0;
  return (
    <div class="switch-help">
      <p>
        <strong>On allows:</strong> {props.entry.allows}
      </p>
      <Show
        when={sandboxed()}
        fallback={
          <p class="field-hint">
            This changes what SlopWorld lets the agent do, not its sandbox. Answering Inbox questions, approving flows,
            pairing browsers and changing the root token stay yours.
          </p>
        }
      >
        <h3>While off</h3>
        <Show
          when={props.entry.off.length}
          fallback={<p class="field-hint">No extra rule: the fixed protections already keep it out.</p>}
        >
          <For each={props.entry.off}>{(name) => <PresetRules name={name} catalog={props.catalog} />}</For>
        </Show>
        <h3>While on</h3>
        <Show
          when={props.entry.on.length}
          fallback={<p class="field-hint">No extra rule: the protection above is simply not applied.</p>}
        >
          <For each={props.entry.on}>{(name) => <PresetRules name={name} catalog={props.catalog} />}</For>
        </Show>
      </Show>
    </div>
  );
}

/** A small "?" that opens what a switch allows and the exact rules behind it. */
export function SwitchHelpButton(props: { entry: SandboxSwitch; catalog: readonly SandboxPreset[] }) {
  return (
    <button
      type="button"
      class="switch-help-button"
      aria-label={`About ${props.entry.label}`}
      title={`About ${props.entry.label}`}
      onClick={(event) => {
        event.preventDefault();
        event.stopPropagation();
        const { entry, catalog } = props;
        openDialog(entry.label, () => <SwitchHelp entry={entry} catalog={catalog} />, { resizable: true });
      }}
    >
      ?
    </button>
  );
}

function ReadMe() {
  return (
    <div class="switch-help">
      <h3>What the sandbox is for</h3>
      <p>
        It keeps an agent from doing damage by accident: reading a token into a transcript, rewriting your shell startup
        files, pushing with your SSH key, poking your desktop. It is a convenience that makes mistakes cheap, not a
        security boundary.
      </p>
      <h3>What it does not do</h3>
      <ul>
        <li>
          Stop a hostile agent, or instructions planted in a repository, issue or web page. Agents run as your user on
          your kernel; a kernel bug or a path nobody thought of is enough to get out.
        </li>
        <li>Keep secret what an agent can read. With network access, anything readable can leave.</li>
        <li>
          Check what an agent writes into a project. Build scripts, git hooks, editor settings and virtualenvs run
          later, outside the sandbox, when you build, commit or open the project. Review before you run.
        </li>
        <li>Survive a Host access switch. Each one gives the agent a way out; the rest stops mattering.</li>
      </ul>
      <h3>When it matters</h3>
      <p>
        Untrusted code, repositories you did not write, or credentials that must not leak belong in a container or a
        virtual machine with only the project inside and no host sockets, or on a machine you can throw away.
      </p>
    </div>
  );
}

export function SandboxAccessSettings() {
  const resource = useApp().services.launchCatalog.presets;
  const catalog = useValue(resource.value);
  onSettled(() => resource.retain());
  const switches = () => catalog()?.switches ?? [];
  // Agent apps whose own preset reaches the host whatever the switches say.
  const hostApps = () => {
    const presets = catalog()?.presets ?? [];
    const owned = switchOwned(switches(), presets);
    return (catalog()?.commands ?? []).flatMap((command) => {
      if (command.kind !== "agent") return [];
      const reach = hostControlPresets(command.sandbox, presets, owned);
      return reach.length ? [{ command, reach }] : [];
    });
  };
  return (
    <>
      <div class="sandbox-readme">
        <Button onClick={() => openDialog("About the sandbox", () => <ReadMe />, { resizable: true })}>Read me!</Button>
      </div>
      <p class="settings-scope">
        Agents run on your whole computer, minus what is turned off here. Every switch allows something; all are off
        until you turn them on. An agent can override any switch in its editor.
      </p>
      <Show when={switches().length} fallback={<Status busy>Loading switches</Status>}>
        <DaemonForm
          id="sandbox-access"
          fields={switchFields(switches())}
          body={(bind) => {
            const on = (entry: SandboxSwitch) => bind(switchPath(entry.id)).value() === "true";
            const hostOn = () => switches().filter((entry) => entry.group === "host" && on(entry));
            return (
              <>
                <Show when={hostOn().length}>
                  <Status
                    error={`Agents can leave the sandbox: ${hostOn()
                      .map((entry) => entry.label)
                      .join(", ")} on.`}
                  />
                </Show>
                <For each={switchGroups}>
                  {(group) => (
                    <section class="switch-group">
                      <h3>{group.title}</h3>
                      <small class="field-hint">{group.note}</small>
                      <Show when={group.id === "host" && hostApps().length}>
                        <Status
                          error={`Can leave the sandbox whatever these say: ${hostApps()
                            .map(
                              ({ command, reach }) =>
                                `${command.description || command.name} (${reach.map((preset) => preset.escapes || preset.name).join("; ")})`,
                            )
                            .join(". ")}.`}
                        />
                      </Show>
                      <For each={switches().filter((entry) => entry.group === group.id)}>
                        {(entry) => {
                          const binding = bind(switchPath(entry.id));
                          return (
                            <SettingRow
                              label={entry.label}
                              hint={entry.allows}
                              error={binding.error()}
                              labelExtra={<SwitchHelpButton entry={entry} catalog={catalog()?.presets ?? []} />}
                            >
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
