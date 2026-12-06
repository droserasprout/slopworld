//! Checkbox actions used by the Agents header and its palette filter.
import type { PreferencesService } from "../../app/services/preferences";
import { allStatuses, formatAgentStatus, parseAgentStatus, statusBits } from "./agentModel";

export function statusChoices(preferences: PreferencesService) {
  const current = () => parseAgentStatus(preferences.layers.get().device.sidebarAgentStatus);
  return Object.entries({ All: allStatuses, ...statusBits }).map(([label, bit]) => ({
    label,
    checked: () => (bit === allStatuses ? current() === allStatuses : !!(current() & bit)),
    keepOpen: true,
    run: () => {
      const mask = current();
      const next = bit === allStatuses ? (mask === allStatuses ? 0 : allStatuses) : mask ^ bit;
      preferences.set("device", "sidebarAgentStatus", formatAgentStatus(next));
    },
  }));
}
