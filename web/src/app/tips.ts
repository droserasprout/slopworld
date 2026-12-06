//! The persona core's words:
//! both clients embed the canonical lists from `shared/`, so neither needs the daemon.

import tipsText from "../../../shared/loading-tips.txt?raw";

// Tips marked ` (` are the sad ones; the marker is for curation and is never shown.
const SAD = " (";

/** Non-blank, non-`#` lines with the trailing sad marker removed. */
export function parseTips(text: string): string[] {
  return text
    .split(/\r?\n/)
    .filter((line) => line.trim() !== "" && !line.startsWith("#"))
    .map((line) => (line.endsWith(SAD) ? line.slice(0, -SAD.length) : line));
}

const tips = parseTips(tipsText);
export const randomTip = (): string => tips[Math.floor(Math.random() * tips.length)]!;
