//! The persona core's words:
//! both clients embed the canonical lists from `shared/`, so neither needs the daemon.

import tipsText from "../../../shared/loading-tips.txt?raw";

// Tips marked ` (` are the sad ones; the marker is for curation and is never shown.
const SAD = " (";

/** Non-blank, non-`#` lines with the trailing sad marker removed; `gentle` leaves the sad ones out. */
export function parseTips(text: string, { gentle = false } = {}): string[] {
  return text
    .split(/\r?\n/)
    .filter((line) => line.trim() !== "" && !line.startsWith("#") && !(gentle && line.endsWith(SAD)))
    .map((line) => (line.endsWith(SAD) ? line.slice(0, -SAD.length) : line));
}

const tips = parseTips(tipsText);
export const randomTip = (): string => tips[Math.floor(Math.random() * tips.length)]!;
/** The unmarked tips, as Grandma mode showed them: the ones the public landing-page demo streams. */
export const gentleTips = parseTips(tipsText, { gentle: true });
