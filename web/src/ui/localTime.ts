//! Full dates for titles and cells, in the time zone and format chosen in Settings.

import { useApp } from "../app/context";
import { formatLocal } from "../platform/locale";
import { useValue } from "./reactive";

/** Formats a time in milliseconds since the epoch. Follows the settings while the component lives. */
export function useLocalTime(): (ms: number | bigint) => string {
  const layers = useValue(useApp().services.preferences.layers);
  return (ms) => formatLocal(new Date(Number(ms)), layers().device);
}
