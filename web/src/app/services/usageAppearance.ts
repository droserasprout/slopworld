//! Usage window names and icons (mod `UsageReadout.Icons`). Choices are this device's
//! preferences; IDs are the mod's RimWorld item names so imported choices keep working,
//! drawn here as Codicons.

import type { IconSlot } from "../../ui/kit/Icon";
import { object, type PreferenceLayer } from "./preferences";

export interface UsageIcon {
  readonly id: string;
  readonly label: string;
  readonly slot?: IconSlot;
}

export const usageIcons: readonly UsageIcon[] = [
  { id: "", label: "Automatic" },
  { id: "WoodLog", label: "Flame", slot: "usage_flame" },
  { id: "Steel", label: "Calendar", slot: "usage_calendar" },
  { id: "Plasteel", label: "Star", slot: "usage_star" },
  { id: "ComponentIndustrial", label: "Gear", slot: "gear" },
  { id: "ComponentSpacer", label: "Chip", slot: "usage_chip" },
  { id: "Jade", label: "Gem", slot: "usage_ruby" },
  { id: "Silver", label: "Card", slot: "usage" },
  { id: "Gold", label: "Briefcase", slot: "usage_briefcase" },
  { id: "SmokeleafJoint", label: "Watch", slot: "usage_watch" },
  { id: "Beer", label: "Coffee", slot: "usage_coffee" },
  { id: "Uranium", label: "Light bulb", slot: "usage_lightbulb" },
  { id: "MedicineIndustrial", label: "Pulse", slot: "usage_pulse" },
  { id: "AIPersonaCore", label: "Sparkle", slot: "usage_sparkle" },
  { id: "Chemfuel", label: "Rocket", slot: "usage_rocket" },
];

/** The built-in windows' icons (`UsageReadout.Known`). */
const KNOWN: Readonly<Record<string, string>> = {
  claude_session: "WoodLog",
  claude_week: "Steel",
  claude_week_opus: "Plasteel",
  claude_week_sonnet: "ComponentIndustrial",
  claude_week_cowork: "Jade",
  claude_spend: "Silver",
  openai_session: "SmokeleafJoint",
  openai_week: "Beer",
  openrouter_balance: "Gold",
};

/** Fallbacks for other windows, only so no two rows share an icon (`UsageReadout.Pool`). */
const POOL = ["Uranium", "Jade", "ComponentSpacer", "MedicineIndustrial", "WoodLog"];

const slotOf = (id: string | undefined) => usageIcons.find((icon) => icon.id && icon.id === id)?.slot;

/**
 * Icon per window key: the device's choice, else the built-in one, else a pool icon
 * nobody else wears. Polled keys pick from the pool first, then the rest, each in
 * ordinal order, so a row's icon does not move as other windows come and go.
 */
export function usageIconSlots(device: PreferenceLayer, active: readonly string[], others: readonly string[]): Map<string, IconSlot | undefined> {
  const chosen = object(device.usageIcons);
  const choice = (key: string) => {
    const id = chosen[key];
    return typeof id === "string" && slotOf(id) ? id : undefined;
  };
  const keys = [...new Set([...Object.keys(KNOWN), ...active, ...others, ...Object.keys(chosen)])];
  const reserved = new Set<string>([...Object.values(KNOWN), ...keys.flatMap((key) => choice(key) ?? [])]);
  const assigned = new Map<string, string | undefined>();
  let next = 0;
  const assign = (batch: readonly string[]) => {
    for (const key of [...batch].sort()) {
      if (assigned.has(key)) continue;
      let id = choice(key) ?? KNOWN[key];
      while (!id && next < POOL.length) {
        const candidate = POOL[next++]!;
        if (!reserved.has(candidate)) id = candidate;
      }
      if (id) reserved.add(id);
      assigned.set(key, id);
    }
  };
  assign(active);
  assign(keys);
  return new Map([...assigned].map(([key, id]) => [key, slotOf(id)]));
}

/** The device's own name for a window, or empty. */
export function usageName(device: PreferenceLayer, key: string): string {
  const name = object(device.usageNames)[key];
  return typeof name === "string" ? name : "";
}
