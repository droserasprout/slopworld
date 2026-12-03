//! Persisted icon IDs and client labels for usage windows.

import { object, type PreferenceLayer } from "./preferences";

export const usageIcons = [
  { id: "", label: "Automatic", glyph: "×" },
  { id: "Silver", label: "Silver", glyph: "◈" },
  { id: "Gold", label: "Gold", glyph: "◆" },
  { id: "Steel", label: "Steel", glyph: "▰" },
  { id: "Jade", label: "Jade", glyph: "◇" },
  { id: "ComponentIndustrial", label: "Component", glyph: "⚙" },
  { id: "AIPersonaCore", label: "Core", glyph: "✦" },
  { id: "MedicineIndustrial", label: "Medicine", glyph: "✚" },
  { id: "Chemfuel", label: "Fuel", glyph: "♨" },
] as const;

export function usageStyle(device: PreferenceLayer, key: string) {
  const name = object(device.usageNames)[key];
  const id = object(device.usageIcons)[key];
  const icon = usageIcons.find((entry) => entry.id === id);
  return { name: typeof name === "string" ? name : "", icon: icon?.id ? icon.glyph : "" };
}
