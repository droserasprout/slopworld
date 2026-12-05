//! The persona core's words (mod `Patch_LoadingTips.RandomTip`, `CoreTip.AdviceAnswers`):
//! both clients embed the canonical lists from `shared/`, so neither needs the daemon.

import tipsText from "../../../shared/loading-tips.txt?raw";
import adviceText from "../../../shared/magic-8-ball.txt?raw";

// Tips marked ` (` are the sad ones; the marker is for curation and is never shown.
const SAD = " (";

/** Non-blank, non-`#` lines with the trailing sad marker removed. */
export function parseTips(text: string): string[] {
  return text.split(/\r?\n/)
    .filter((line) => line.trim() !== "" && !line.startsWith("#"))
    .map((line) => (line.endsWith(SAD) ? line.slice(0, -SAD.length) : line));
}

export function parseAdvice(text: string): string[] {
  return text.split(/\r?\n/).filter((line) => line.trim() !== "");
}

const tips = parseTips(tipsText);
const advice = parseAdvice(adviceText);
const pick = (pool: readonly string[]): string => pool[Math.floor(Math.random() * pool.length)]!;

export const randomTip = (): string => pick(tips);
export const randomAdvice = (): string => pick(advice);
