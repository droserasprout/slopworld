//! Appearance › Workspace: sidebar, density, and top bar.

import { useApp } from "../../../app/context";
import { allStatuses, formatAgentStatus, parseAgentStatus, statusBits } from "../../../sidebar/agents/agentModel";
import { Checkbox } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { controls, Group, options, SettingRow } from "../controls";

export function Sidebar() {
  const c = controls();
  const { workspace } = useApp();
  const visible = useValue(workspace.sidebarVisible);
  return (
    <Group title="Workspace chrome" scope="device">
      <SettingRow label="Show sidebar" reset={visible() ? undefined : () => workspace.resetSidebarVisibility()}>
        <Checkbox
          bare
          label="Show sidebar"
          checked={visible}
          onChange={(value) => {
            if (visible() !== value) workspace.toggleSidebar();
          }}
        />
      </SettingRow>
      {c.select("device", "sidebarSide", "Sidebar position", options(["left", "Left"], ["right", "Right"]), "left")}
      {c.check(
        "device",
        "agentIndicators",
        "Show agent status indicators",
        true,
        "Show [a]utostart, [h]ost-network, and other flags in agent rows",
      )}
      <AgentFilter />
      {c.check("device", "statusbarUsage", "Show provider usage in the top bar", true)}
      {c.check("device", "statusbarJukebox", "Show jukebox", true)}
      {c.check("device", "statusbarBoard", "Show board button", true)}
      {c.check("device", "usageSpent", "Show usage spent instead of remaining")}
      {c.select("device", "uiDensity", "Density", options(["default", "Default"], ["compact", "Compact"]), "default")}
      {c.select(
        "device",
        "statusbarSummaryPosition",
        "Session title position",
        options(["left", "Left"], ["center", "Center"]),
        "left",
      )}
    </Group>
  );
}

function AgentFilter() {
  const c = controls();
  const mask = () => parseAgentStatus(c.read("device", "sidebarAgentStatus"));
  return (
    <SettingRow
      label="Visible agent states"
      reset={mask() === allStatuses ? undefined : () => c.reset("device", "sidebarAgentStatus")}
    >
      {Object.entries(statusBits).map(([label, bit]) => (
        <Checkbox
          label={label}
          checked={() => !!(mask() & bit)}
          onChange={() => c.set("device", "sidebarAgentStatus", formatAgentStatus(mask() ^ bit))}
        />
      ))}
    </SettingRow>
  );
}

export function Notifications() {
  const c = controls();
  return (
    <Group title="Alerts" scope="device">
      {c.check("device", "showAlerts", "Show alerts inside the workspace", true)}
    </Group>
  );
}
