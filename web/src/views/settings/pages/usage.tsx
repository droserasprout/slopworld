//! Integrations › Usage: one table of usage windows. Polling and
//! intervals are daemon draft fields; display names and icons are this device's.

import { onSettled, Show } from "solid-js";
import { useApp } from "../../../app/context";
import { object } from "../../../app/services/preferences";
import { usageIcons } from "../../../app/services/usageAppearance";
import type { ConfigResult, UsageSnapshot } from "../../../protocol/gen/slopworld_pb";
import { Checkbox, TextInput } from "../../../ui/kit/Fields";
import { IconPicker } from "../../../ui/kit/IconPicker";
import { type Column, Table } from "../../../ui/kit/Table";
import { useValue } from "../../../ui/reactive";
import { type ConfigField, configKey, DaemonForm, daemonSettings, type FieldBinding } from "../ConfigPage";
import { controls, SettingRow } from "../controls";

const seconds = (value: string) =>
  Number(value) >= 10 && Number(value) <= 2_147_483_647 ? undefined : "Enter a value from 10 to 2,147,483,647 seconds.";

interface Row {
  key: string;
  label: string;
  defaultPoll: boolean;
}

/** The windows to list: the built-in ones, those a poll discovered, then others saved in the file. */
export function usageRows(
  reply: Pick<ConfigResult, "metadata" | "values"> | null,
  snapshot: Pick<UsageSnapshot, "catalog"> | null,
): Row[] {
  const rows = new Map<string, Row>();
  const add = (row: Row) => {
    if (!rows.has(row.key)) rows.set(row.key, row);
  };
  for (const { key, label, defaultPoll } of reply?.metadata?.usageCatalog ?? []) add({ key, label, defaultPoll });
  // Windows of a provider the catalog does not list stay in the file unshown.
  const provider = (key: string) => key.split("_")[0];
  const providers = new Set([...rows.keys()].map(provider));
  const optional = (key: string, label: string) => {
    if (providers.has(provider(key))) add({ key, label, defaultPoll: false });
  };
  // One setting covers a window of every account: drop the account from the key and the label.
  for (const { key, label } of snapshot?.catalog ?? []) optional(key.split("~")[0]!, label.split(" · ")[0]!);
  for (const key of Object.keys(reply?.values?.daemon?.usageItems ?? {})) optional(key, key);
  return [...rows.values()];
}

export function UsageSettings() {
  const { hub, services } = useApp();
  const config = useValue(daemonSettings(hub).config.value);
  const snapshot = useValue(services.usage.value);
  onSettled(() => services.usage.retain());
  const c = controls();
  const rows = () => usageRows(config(), snapshot());
  const fields = (): readonly ConfigField[] => [
    { path: "daemon.usage_poll_secs", label: "Global polling interval (seconds)", kind: "number", validate: seconds },
    ...rows().flatMap(({ key, label, defaultPoll }): ConfigField[] => {
      const path = `daemon.usage_items.${configKey(key)}`;
      return [
        {
          path: `${path}.poll`,
          label: `Poll ${label}`,
          kind: "boolean",
          factoryValue: () => String(defaultPoll),
          read: (values) => String(values.daemon?.usageItems[key]?.poll ?? defaultPoll),
        },
        {
          path: `${path}.interval_secs`,
          label: `${label} interval (seconds, blank inherits global)`,
          kind: "number",
          emptyNumber: true,
          factoryValue: () => "",
          validate: (value) => (value ? seconds(value) : undefined),
          read: (values) => {
            const value = values.daemon?.usageItems[key]?.intervalSecs;
            return value && value > 0n ? String(value) : "";
          },
        },
      ];
    }),
  ];
  const edit = (kind: "usageIcons" | "usageNames", key: string, value: string) => {
    const choices = { ...object(c.read("device", kind)) };
    if (value) choices[key] = value;
    else delete choices[key];
    if (Object.keys(choices).length) c.set("device", kind, choices);
    else c.reset("device", kind);
  };
  const path = (key: string) => `daemon.usage_items.${configKey(key)}`;
  const table = (bind: (path: string) => FieldBinding) => {
    const global = bind("daemon.usage_poll_secs");
    const columns: readonly Column<Row>[] = [
      {
        label: "Name",
        cell: (row) => {
          const name = () => String(object(c.read("device", "usageNames"))[row.key] ?? "");
          return (
            <TextInput
              label={`${row.label} name`}
              value={name()}
              placeholder={row.label}
              onInput={(value) => edit("usageNames", row.key, value)}
            />
          );
        },
      },
      {
        label: "Icon",
        width: 72,
        align: "center",
        cell: (row) => {
          const icon = () => String(object(c.read("device", "usageIcons"))[row.key] ?? "");
          return (
            <IconPicker
              label={`${row.label} icon`}
              value={icon()}
              choices={usageIcons}
              onChange={(value) => edit("usageIcons", row.key, value)}
            />
          );
        },
      },
      {
        label: "Polling",
        width: 80,
        align: "center",
        cell: (row) => {
          const poll = bind(`${path(row.key)}.poll`);
          return (
            <Checkbox
              bare
              label={`Poll ${row.label}`}
              checked={() => poll.value() === "true"}
              onChange={(value) => poll.edit(String(value))}
            />
          );
        },
      },
      {
        label: "Interval (seconds)",
        width: 150,
        cell: (row) => {
          const interval = bind(`${path(row.key)}.interval_secs`);
          return (
            <span
              class="usage-interval"
              title={interval.error() ?? "Polling interval in seconds. Blank uses the global interval."}
            >
              <TextInput
                label={`${row.label} interval`}
                value={interval.value()}
                placeholder={global.value() || "global"}
                onInput={interval.edit}
              />
            </span>
          );
        },
      },
    ];
    const errors = () =>
      rows()
        .map((row) => bind(`${path(row.key)}.interval_secs`).error())
        .filter(Boolean);
    return (
      <>
        <SettingRow
          label="Global polling interval (seconds)"
          error={global.error()}
          hint="Used for all providers unless overridden below. Failed requests double the delay up to 30 minutes."
        >
          <TextInput label="Global polling interval (seconds)" value={global.value()} onInput={global.edit} />
        </SettingRow>
        <p class="settings-scope">
          Claude and Codex usage is read for each account their profiles (Settings › Storage) are logged in to. This
          computer's own logins are never read: with no profile logged in, a provider shows no rows.
        </p>

        <Table<Row>
          rows={rows()}
          columns={columns}
          key={(row) => row.key}
          empty="The daemon reports no usage windows."
        />
        <Show when={errors().length > 0}>
          <small class="field-error">{errors()[0]}</small>
        </Show>
      </>
    );
  };
  return (
    <DaemonForm
      id="usage"
      fields={fields()}
      body={table}
      save={(changes, apply) => {
        const values = { ...changes };
        const existing = config()?.values?.daemon?.usageItems ?? {};
        for (const { key, defaultPoll } of rows()) {
          const poll = `${path(key)}.poll`;
          if (
            !Object.hasOwn(existing, key) &&
            !Object.hasOwn(values, poll) &&
            Object.hasOwn(values, `${path(key)}.interval_secs`)
          ) {
            values[poll] = String(defaultPoll);
          }
        }
        return apply(values);
      }}
    />
  );
}
