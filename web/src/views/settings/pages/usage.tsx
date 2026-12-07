//! Integrations › Usage: one table of usage windows. Polling and
//! intervals are daemon draft fields; display names and icons are this device's.

import { Show } from "solid-js";
import { useApp } from "../../../app/context";
import { object } from "../../../app/services/preferences";
import { usageIcons } from "../../../app/services/usageAppearance";
import { Checkbox, TextInput } from "../../../ui/kit/Fields";
import { IconPicker } from "../../../ui/kit/IconPicker";
import { type Column, Table } from "../../../ui/kit/Selector";
import { useValue } from "../../../ui/reactive";
import { type ConfigField, configKey, DaemonForm, daemonSettings, type FieldBinding } from "../ConfigPage";
import { controls, SettingRow } from "../controls";

const seconds = (value: string) =>
  Number(value) >= 10 && Number(value) <= 2_147_483_647 ? undefined : "Enter a value from 10 to 2,147,483,647 seconds.";

export function UsageSettings() {
  const { hub } = useApp();
  const config = useValue(daemonSettings(hub).config.value);
  const c = controls();
  const rows = () => {
    const reply = config();
    const entries =
      reply?.metadata?.usageCatalog.map(({ key, label, defaultPoll }) => ({ key, label, defaultPoll })) ?? [];
    const known = new Set(entries.map(({ key }) => key));
    return [
      ...entries,
      ...Object.keys(reply?.values?.daemon?.usageItems ?? {})
        .filter((key) => !known.has(key))
        .map((key) => ({ key, label: key, defaultPoll: false })),
    ];
  };
  const fields = (): readonly ConfigField[] => [
    { path: "daemon.usage_poll_secs", label: "Global polling interval (seconds)", kind: "number", validate: seconds },
    { path: "daemon.openrouter_key_file", label: "OpenRouter key file" },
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
  interface Row {
    key: string;
    label: string;
    defaultPoll: boolean;
  }
  const path = (key: string) => `daemon.usage_items.${configKey(key)}`;
  const table = (bind: (path: string) => FieldBinding) => {
    const global = bind("daemon.usage_poll_secs");
    const openrouter = bind("daemon.openrouter_key_file");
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
          Claude and Codex usage is read with the login of their “default” profile (Settings › Storage), or with this
          computer's own login when that profile has none.
        </p>
        <SettingRow
          label="OpenRouter key file"
          error={openrouter.error()}
          hint="Read for each request. Leave blank to use OPENROUTER_API_KEY."
        >
          <TextInput label="OpenRouter key file" value={openrouter.value()} onInput={openrouter.edit} monospace />
        </SettingRow>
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
