//! App profiles: SlopWorld's own copies of Claude Code and Codex configuration homes.

import { createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../../app/context";
import { formatLocal } from "../../../platform/locale";
import type { AgentProfile, ProfileApp } from "../../../protocol/gen/slopworld_pb";
import { describeError } from "../../../protocol/wire";
import { Button, Status } from "../../../ui/kit/Fields";
import { confirmDialog, promptText } from "../../../ui/kit/prompts";
import { type Column, Table } from "../../../ui/kit/Table";
import { useValue } from "../../../ui/reactive";
import { showCodeList } from "../../browse/codeScreen";

const importNote =
  "Import copies settings, instructions, skills, agents, commands, plugins and MCP servers from this computer. Logins, transcripts and history are never copied: log in once inside an agent.";

/** The profiles resource, retained while the caller is mounted. */
export function useProfiles() {
  const { launchCatalog } = useApp().services;
  const value = useValue(launchCatalog.profiles.value);
  const error = useValue(launchCatalog.profiles.error);
  onSettled(() => launchCatalog.profiles.retain());
  return { value, error };
}

/** "Import from this computer" or "Start empty" for a profile that does not exist yet. */
export function MissingProfile(props: {
  app: Pick<ProfileApp, "name" | "label">;
  name: string;
  /** What the agent is waiting for; replaces the generic sentence. */
  reason?: string;
  onCreated?: () => void;
}) {
  const { launchCatalog } = useApp().services;
  const [busy, setBusy] = createSignal(false);
  const [failure, setFailure] = createSignal("");
  const create = async (fromHost: boolean) => {
    setBusy(true);
    setFailure("");
    try {
      await launchCatalog.createProfile(props.app.name, props.name, fromHost);
      props.onCreated?.();
    } catch (error) {
      setFailure(describeError(error));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div class="profile-missing">
      <Status error={failure() || undefined}>
        {props.reason ?? `No ${props.app.label} profile “${props.name}” yet. Agents using it cannot start.`}
      </Status>
      <small class="field-hint">{importNote}</small>
      <div class="settings-actions">
        <Button kind="primary" disabled={busy()} onClick={() => void create(true)}>
          Import from this computer
        </Button>
        <Button disabled={busy()} onClick={() => void create(false)}>
          Start empty
        </Button>
      </div>
    </div>
  );
}

/** Ask for a name, then create the profile empty or imported. */
function newProfile(app: ProfileApp, taken: () => readonly string[]) {
  const { launchCatalog } = useApp().services;
  return (fromHost: boolean) =>
    promptText({
      title: `New ${app.label} profile`,
      note: fromHost ? importNote : "Starts empty: no settings, no MCP servers, not logged in.",
      action: fromHost ? "Import" : "Create",
      validate: (name) =>
        !/^[A-Za-z0-9_-][A-Za-z0-9_.-]{0,63}$/.test(name.trim())
          ? "Use letters, digits, '-', '_' and '.'; do not start with '.'."
          : taken().includes(name.trim())
            ? "A profile with this name exists."
            : null,
      submit: (name) => launchCatalog.createProfile(app.name, name.trim(), fromHost),
    });
}

export function ProfilesSection() {
  const app = useApp();
  const { launchCatalog } = app.services;
  const { value, error } = useProfiles();
  const layers = useValue(app.services.preferences.layers);
  const [failure, setFailure] = createSignal("");
  const run = (action: () => Promise<unknown>) => {
    setFailure("");
    action().catch((error) => setFailure(describeError(error)));
  };
  const profilesOf = (name: string) => value()?.profiles.filter((profile) => profile.app === name) ?? [];
  const columns = (entry: ProfileApp): readonly Column<AgentProfile>[] => [
    {
      label: `${entry.label} profiles`,
      cell: (profile) => (
        <div class="table-stack">
          <div>
            <strong>{profile.name}</strong>{" "}
            <span class="muted">
              {profile.loggedIn ? "logged in" : "not logged in"} ·{" "}
              {profile.usedBy.length ? `used by ${profile.usedBy.join(", ")}` : "no agent uses it"}
              {profile.running.length ? ` · running: ${profile.running.join(", ")}` : ""}
            </span>
          </div>
          <div class="settings-path" title={profile.path}>
            {profile.path}
            <Show when={profile.modified > 0n}>
              {" · "}
              <time>{formatLocal(new Date(Number(profile.modified) * 1000), layers().device)}</time>
            </Show>
          </div>
        </div>
      ),
    },
    {
      label: "Actions",
      width: 300,
      cell: (profile) => (
        <div class="settings-actions">
          <Button
            onClick={() => {
              app.services.files.focusStorage(profile.path, `${entry.label}: ${profile.name}`);
              showCodeList(app);
            }}
          >
            Explore
          </Button>
          <Button
            onClick={() =>
              confirmDialog(
                `Copy this computer's ${entry.label} configuration into “${profile.name}”? Files of the same name are replaced; its login and transcripts stay.`,
                () => run(() => launchCatalog.importProfile(entry.name, profile.name)),
              )
            }
          >
            Import from this computer
          </Button>
          <Button
            kind="danger"
            disabled={profile.running.length > 0}
            title={profile.running.length ? stopFirst(profile.running) : undefined}
            onClick={() =>
              confirmDialog(
                `Delete the ${entry.label} profile “${profile.name}” with its login and transcripts?${
                  profile.usedBy.length ? ` ${profile.usedBy.join(", ")} cannot start until it exists again.` : ""
                }`,
                () => run(() => launchCatalog.removeProfile(entry.name, profile.name)),
                true,
              )
            }
          >
            Delete
          </Button>
          <Show when={profile.running.length}>
            <span class="muted">{stopFirst(profile.running)}</span>
          </Show>
        </div>
      ),
    },
  ];
  return (
    <section class="settings-group">
      <h3>App profiles</h3>
      <p class="settings-scope">
        Agents never use this computer's own Claude Code or Codex configuration. Each agent picks a profile here (“
        {value()?.defaultName ?? "default"}” unless its editor says otherwise); agents on one profile share its login,
        settings, hooks and MCP servers.
      </p>
      <Status busy={!value() && !error()} error={failure() || error() || undefined} />
      <For each={value()?.apps ?? []}>
        {(entry) => {
          const create = newProfile(entry, () => profilesOf(entry.name).map((profile) => profile.name));
          return (
            <div class="profile-app">
              <Show when={!profilesOf(entry.name).some((profile) => profile.name === value()?.defaultName)}>
                <MissingProfile app={entry} name={value()?.defaultName ?? "default"} />
              </Show>
              <small class="field-hint">Mounted over {entry.paths.join(", ")} in each agent.</small>
              <Table rows={profilesOf(entry.name)} columns={columns(entry)} empty={`No ${entry.label} profiles.`} />
              <div class="settings-actions">
                <Button onClick={() => create(true)}>New profile from this computer</Button>
                <Button onClick={() => create(false)}>New empty profile</Button>
              </div>
            </div>
          );
        }}
      </For>
    </section>
  );
}

/** Why Delete is disabled: the profile's files are in use while its agents run. */
function stopFirst(running: readonly string[]): string {
  return `Stop ${running.join(", ")} to delete this profile.`;
}
