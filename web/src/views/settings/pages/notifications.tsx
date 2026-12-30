//! Agents › Notifications: which agent and task events notify (global, daemon-owned),
//! plus this device's workspace alerts and system notification permission.

import { createSignal } from "solid-js";
import { requestSystemNotifications, systemNotificationsAvailable } from "../../../app/notifications";
import { Button } from "../../../ui/kit/Fields";
import { type ConfigField, DaemonForm } from "../ConfigPage";
import { controls, Group, SettingRow } from "../controls";

const events: readonly [key: string, label: string][] = [
  ["turn_ended", "Agent finished a turn"],
  ["needs_input", "Agent needs input (terminal bell)"],
  ["session_died", "Agent exited unexpectedly"],
  ["task_done", "Task you sent finished"],
  ["task_failed", "Task you sent failed"],
  ["decision", "Decision waiting in the Inbox"],
  ["flow_notice", "Notice from a flow"],
  ["flow_failed", "Flow run failed"],
];

const fields: readonly ConfigField[] = [
  ...events.flatMap(([key, label]): ConfigField[] => [
    { path: `daemon.notifications.${key}.in_app`, label: `${label}: in the workspace`, kind: "boolean" },
    { path: `daemon.notifications.${key}.os`, label: `${label}: system notification`, kind: "boolean" },
  ]),
  {
    path: "daemon.notifications.min_work_secs",
    label: "Minimum turn length before notifying (seconds)",
    kind: "number",
  },
];

const permissionText: Record<NotificationPermission | "unavailable", string> = {
  granted: "Allowed",
  denied: "Blocked; allow notifications for this site in the browser",
  default: "Not allowed yet",
  unavailable: "Not supported here",
};

function currentPermission(): NotificationPermission | "unavailable" {
  return systemNotificationsAvailable() ? Notification.permission : "unavailable";
}

function SystemPermission() {
  const [permission, setPermission] = createSignal(currentPermission());
  return (
    <SettingRow label="System notifications" hint={permissionText[permission()]}>
      <Button
        disabled={permission() !== "default"}
        onClick={() => {
          void requestSystemNotifications().then(setPermission, () => setPermission(currentPermission()));
        }}
      >
        Allow
      </Button>
    </SettingRow>
  );
}

export function NotificationsSettings() {
  const c = controls();
  return (
    <>
      <DaemonForm id="notifications" fields={fields} />
      <Group title="This device" scope="device">
        {c.check("device", "showAlerts", "Show alerts inside the workspace", true)}
        <SystemPermission />
      </Group>
    </>
  );
}
