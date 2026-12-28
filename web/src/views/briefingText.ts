//! Limits of the texts users add to the agent briefing, as the daemon checks them
//! (`slopd/src/shared/briefing.rs`, `config/validation.rs`).

/** Longest text of most rules, in characters. */
export const RULE_LIMIT = 1200;
/** Longest text of the Finishing rule. */
export const FINISHING_LIMIT = 500;
/** Longest project text, in characters. */
export const PROJECT_TEXT_LIMIT = 2000;

/** Characters as the daemon counts them: an emoji is one. */
export function textLength(text: string): number {
  return [...text].length;
}

export function briefingTextError(text: string, limit: number): string | undefined {
  const length = textLength(text);
  if (length > limit) return `${length} characters; at most ${limit} are allowed.`;
  if (/[^\P{Cc}\t\n]/u.test(text)) return "Remove control characters other than tabs and line breaks.";
  return undefined;
}
