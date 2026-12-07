//! Usage window names and icons. Choices are this device's preferences.

import type { IconSlot } from "../../ui/kit/Icon";
import { object, type PreferenceLayer } from "./preferences";

export interface UsageIcon {
  readonly id: string;
  readonly label: string;
  readonly slot?: IconSlot;
}

export const usageIcons: readonly UsageIcon[] = [
  { id: "", label: "Automatic" },
  { id: "claude", label: "Claude", slot: "usage_claude" },
  { id: "openai", label: "OpenAI", slot: "usage_openai" },
  { id: "flame", label: "Flame", slot: "usage_flame" },
  { id: "calendar", label: "Calendar", slot: "usage_calendar" },
  { id: "star", label: "Star", slot: "usage_star" },
  { id: "gear", label: "Gear", slot: "gear" },
  { id: "chip", label: "Chip", slot: "usage_chip" },
  { id: "gem", label: "Gem", slot: "usage_ruby" },
  { id: "card", label: "Card", slot: "usage" },
  { id: "briefcase", label: "Briefcase", slot: "usage_briefcase" },
  { id: "watch", label: "Watch", slot: "usage_watch" },
  { id: "coffee", label: "Coffee", slot: "usage_coffee" },
  { id: "lightbulb", label: "Light bulb", slot: "usage_lightbulb" },
  { id: "pulse", label: "Pulse", slot: "usage_pulse" },
  { id: "sparkle", label: "Sparkle", slot: "usage_sparkle" },
  { id: "rocket", label: "Rocket", slot: "usage_rocket" },
];

/** The built-in windows' icons: each provider's mark. */
const KNOWN: Readonly<Record<string, string>> = {
  claude_session: "claude",
  claude_week: "claude",
  claude_week_opus: "claude",
  claude_week_sonnet: "claude",
  claude_week_cowork: "claude",
  claude_spend: "claude",
  openai_session: "openai",
  openai_week: "openai",
};

/** Fallbacks for other windows, only so no two rows share an icon. */
const POOL = ["lightbulb", "gem", "chip", "pulse", "flame"];

/** A further account's window (`claude_session~work`) wears its kind's icon. */
const baseKey = (key: string) => key.split("~")[0] ?? key;

const slotOf = (id: string | undefined) => usageIcons.find((icon) => icon.id && icon.id === id)?.slot;

/**
 * Icon per window key: the device's choice, else the built-in one, else a pool icon
 * nobody else wears. Polled keys pick from the pool first, then the rest, each in
 * ordinal order, so a row's icon does not move as other windows come and go.
 */
export function usageIconSlots(
  device: PreferenceLayer,
  active: readonly string[],
  others: readonly string[],
): Map<string, IconSlot | undefined> {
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
      let id = choice(key) ?? choice(baseKey(key)) ?? KNOWN[baseKey(key)];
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

/**
 * Rows that wear the same icon share one top-bar chip, such as a provider's session
 * and weekly windows. Groups keep the order of their first row; rows without an icon
 * stand alone.
 */
export function usageIconGroups<T>(
  rows: readonly T[],
  slot: (row: T) => IconSlot | undefined,
): { slot?: IconSlot; rows: T[] }[] {
  const groups: { slot?: IconSlot; rows: T[] }[] = [];
  const bySlot = new Map<IconSlot, { slot?: IconSlot; rows: T[] }>();
  for (const row of rows) {
    const icon = slot(row);
    const group = icon && bySlot.get(icon);
    if (group) {
      group.rows.push(row);
      continue;
    }
    const created = { slot: icon, rows: [row] };
    if (icon) bySlot.set(icon, created);
    groups.push(created);
  }
  return groups;
}

/** The device's own name for a window, or empty. */
export function usageName(device: PreferenceLayer, key: string): string {
  const name = object(device.usageNames)[key];
  return typeof name === "string" ? name : "";
}
