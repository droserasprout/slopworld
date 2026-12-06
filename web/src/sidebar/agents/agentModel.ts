//! Eligibility shared by the Agents row menu and palette, and the persisted
//! status selection.

import { visibleAgentState } from "../../app/services/sessions";
import type { SessionView } from "../../protocol/gen/slopworld_pb";

export const statusBits = { Active: 1, Idle: 2, Down: 4, Shells: 8 } as const;
export const allStatuses = 15;

export function parseAgentStatus(value: unknown): number {
  let mask = 0;
  const words = typeof value === "string" ? value.split(/[,|]/) : [];
  for (const raw of words) {
    const word = raw.trim().toLowerCase();
    if (word === "all") return allStatuses;
    if (word === "none") return 0;
    for (const [label, bit] of Object.entries(statusBits)) {
      if (word === label.toLowerCase()) mask |= bit;
    }
  }
  return mask || allStatuses;
}

export function formatAgentStatus(mask: number): string {
  if (mask === allStatuses) return "all";
  return (
    Object.entries(statusBits)
      .filter(([, bit]) => mask & bit)
      .map(([label]) => label.toLowerCase())
      .join(",") || "none"
  );
}

export function matchesStatus(mask: number, session: SessionView): boolean {
  if (!session.worker?.enabled && (session.host || session.ephemeral)) return !!(mask & statusBits.Shells);
  const state = visibleAgentState(session);
  return !!(mask & (state === "working" ? statusBits.Active : state === "idle" ? statusBits.Idle : statusBits.Down));
}

export const savedAgent = (s: SessionView) => !s.ephemeral && !s.host;
export const editableAgent = (s: SessionView) => !s.host && (!s.ephemeral || !!s.worker?.enabled);
export const duplicableAgent = (s: SessionView) => !s.host && !s.worker?.enabled && !!s.project;
export const shellAgent = (s: SessionView) => duplicableAgent(s) && !s.ephemeral;
export const resumableAgent = (s: SessionView) =>
  savedAgent(s) &&
  !s.worker?.enabled &&
  !s.runtime?.alive &&
  !s.runtime?.autoResumePending &&
  s.launch?.resumeSupported === true;

/**
 * The daemon's session name rule (`session/validation.rs` `check_name`): names are tmux
 * targets, so no whitespace, control characters, `:` or `.`, no target sigil first,
 * no `* ? [` and no trailing `;`. Empty names are the caller's own message.
 */
export function sessionNameError(name: string): string | null {
  if (!name) return null;
  if (/[\s\p{Cc}:.]/u.test(name)) return "Enter a session name without whitespace, colon, or period.";
  if (/^[$@%=!~+\-{]/.test(name) || /[*?[]/.test(name) || name.endsWith(";")) {
    return "Start the session name with a letter or digit, and do not use * ? [ or a trailing semicolon.";
  }
  return null;
}

export function labelError(label: string): string | null {
  return [...label.trim()].length > 60 ? "Use at most 60 characters." : null;
}

/** SidebarRowRenderer suppresses machine titles, expands truncated shell paths
 * and keeps a fixed label visible even when an agent stops. A label replaces the
 * live title rather than joining it. `liveTitle` is a fresher title from a
 * subscribed terminal's frames; the catalog's runtime title is the fallback. */
export function rowSummary(session: SessionView, hostname: string, liveTitle = ""): string {
  const clean = (value: string) => value.replace(/[\u0000-\u001f\u007f-\u009f]/g, " ").trim();
  const label = clean(session.label);
  if (label) return label;
  if (!session.runtime?.alive && !session.host && !session.ephemeral) return "";
  const title = clean(liveTitle || session.runtime?.title || "");
  if (title.toLowerCase() === hostname.toLowerCase() || title.toLowerCase() === "localhost") return "";
  const suffix = /^[.…]+(.{3,})$/.exec(title)?.[1];
  return session.host && suffix && session.dir.endsWith(suffix) ? session.dir : title;
}

export function processName(session: SessionView): string {
  const prefix = session.project && session.project + "-";
  return prefix && session.name.startsWith(prefix) ? session.name.slice(prefix.length) : session.name;
}
