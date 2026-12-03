//! Appearance › Workspace: sidebar, density, status bar and clock (mod `WorkspacePage`).

import { For } from "solid-js";
import { useApp } from "../../../app/context";
import { Checkbox } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { controls, Group, options, SettingRow } from "../controls";

export function Sidebar() {
  const c = controls();
  const { workspace } = useApp();
  const visible = useValue(workspace.sidebarVisible);
  return <Group title="Workspace chrome" scope="device">
    <SettingRow label="Show sidebar" reset={visible() ? undefined : () => workspace.resetSidebarVisibility()}>
      <Checkbox bare label="Show sidebar" checked={visible} onChange={(value) => {
        if (visible() !== value) workspace.toggleSidebar();
      }} />
    </SettingRow>
    {c.select("device", "sidebarSide", "Sidebar position", options(["left", "Left"], ["right", "Right"]), "left")}
    {c.check("device", "agentIndicators", "Show agent startup and network indicators", true)}
    <AgentFilter />
    {c.check("device", "statusbarUsage", "Show provider usage", true)}
    {c.check("device", "statusbarJukebox", "Show jukebox", true)}
    {c.check("device", "statusbarBoard", "Show board shortcut", true)}
    {c.check("device", "usageSpent", "Show usage spent instead of remaining")}
    {c.select("device", "uiDensity", "Density", options(["default", "Default"], ["compact", "Compact"]), "default")}
    {c.select("device", "statusbarSummaryPosition", "Session title position", options(["left", "Left"], ["center", "Center"]), "left")}
    {c.select("device", "statusbarClockPosition", "Clock position", options(["right", "Right"], ["center", "Center"], ["hidden", "Hidden"]), "right")}
  </Group>;
}

function AgentFilter() {
  const c = controls();
  const states = [
    ["working", "Working"], ["idle", "Idle"], ["down", "Down"],
  ] as const;
  const visible = () => {
    const raw = c.read("device", "sidebarAgentStatus");
    if (!Array.isArray(raw)) return states.map(([id]) => id);
    return raw.map((value) => value === "active" ? "working" : value);
  };
  return <SettingRow label="Visible agent states" reset={states.every(([id]) => visible().includes(id)) ? undefined
    : () => c.reset("device", "sidebarAgentStatus")}>
    <For each={states}>{([id, label]) => <Checkbox label={label} checked={() => visible().includes(id)}
      onChange={(value) => c.set("device", "sidebarAgentStatus", value ? [...visible(), id] : visible().filter((item) => item !== id))} />
    }</For>
  </SettingRow>;
}

export function Notifications() {
  const c = controls();
  return <Group title="Alerts" scope="device">
    {c.check("device", "showAlerts", "Show alerts inside the workspace", true)}
  </Group>;
}

