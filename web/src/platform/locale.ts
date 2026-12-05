//! Locale formatting for workspace timestamps.

type LocalePreferences = { timeZone?: unknown; timeFormat?: unknown; dateFormat?: unknown };

export function timeZones(): string[] {
  return typeof Intl.supportedValuesOf === "function" ? Intl.supportedValuesOf("timeZone") : [];
}

export function formatLocal(date: Date, preferences: LocalePreferences, part: "both" | "time" = "both"): string {
  const timeZone =
    typeof preferences.timeZone === "string" && preferences.timeZone !== "auto"
      ? preferences.timeZone || undefined
      : undefined;
  const formatter = (options: Intl.DateTimeFormatOptions) => {
    try {
      return new Intl.DateTimeFormat(undefined, { ...options, timeZone });
    } catch {
      return new Intl.DateTimeFormat(undefined, options);
    }
  };
  const time = formatter({
    hour: "numeric",
    minute: "2-digit",
    hourCycle: preferences.timeFormat === "12-hour" ? "h12" : "h23",
  }).format(date);
  if (part === "time") return time;
  const values = Object.fromEntries(
    formatter({
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      calendar: "gregory",
    })
      .formatToParts(date)
      .map(({ type, value }) => [type, value]),
  );
  const { year, month, day } = values;
  const dayLabel =
    preferences.dateFormat === "dd/MM/yyyy"
      ? `${day}/${month}/${year}`
      : preferences.dateFormat === "MM/dd/yyyy"
        ? `${month}/${day}/${year}`
        : `${year}-${month}-${day}`;
  return `${dayLabel} ${time}`;
}
