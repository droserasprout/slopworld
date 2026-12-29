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

/** A roll-up's line: how many workers, then what most needs a look. */
export function workersLine(workers: readonly SessionView[]): string {
  const states = workers.map(visibleAgentState);
  const count = (state: string) => states.filter((each) => each === state).length;
  const total = `${workers.length} worker${workers.length === 1 ? "" : "s"}`;
  if (count("down")) return `${total} · ${count("down")} stopped`;
  return `${total} · ${count("working") ? `${count("working")} working` : "idle"}`;
}

/** The daemon's `check_name` rule (`session/validation.rs`): names are tmux targets. It checks
 * only new names, so an agent keeps the one it has (`current`). */
export function sessionNameError(name: string, current?: string): string | null {
  if (!name || name === current) return null;
  if (/[\s\p{Cc}:.]/u.test(name)) return "Enter a session name without whitespace, colon, or period.";
  if (/^[$@%=!~+\-{]/.test(name) || /[*?[]/.test(name) || name.endsWith(";")) {
    return "Start the session name with a letter or digit, and do not use * ? [ or a trailing semicolon.";
  }
  if (/[#\\]/.test(name)) return "Do not use # or \\ in the session name.";
  if ([...name].length > 100) return "Use at most 100 characters in the session name.";
  return null;
}

export function labelError(label: string): string | null {
  return [...label.trim()].length > 60 ? "Use at most 60 characters." : null;
}

/** SidebarRowRenderer suppresses machine titles, expands truncated shell paths
 * and keeps a fixed label visible even when an agent stops. A label replaces the
 * title rather than joining it. `title` is the caller's freshest one: a subscribed
 * terminal's frames, else the hub's `listedTitles`. */
export function rowSummary(session: SessionView, hostname: string, title: string | undefined): string {
  const clean = (value: string) => value.replace(/[\u0000-\u001f\u007f-\u009f]/g, " ").trim();
  const label = clean(session.label);
  if (label) return label;
  if (!session.runtime?.alive && !session.host && !session.ephemeral) return "";
  const shown = clean(title ?? "");
  if (shown.toLowerCase() === hostname.toLowerCase() || shown.toLowerCase() === "localhost") return "";
  const suffix = /^[.…]+(.{3,})$/.exec(shown)?.[1];
  return session.host && suffix && session.dir.endsWith(suffix) ? session.dir : shown;
}

export function processName(session: SessionView): string {
  const prefix = session.project && session.project + "-";
  return prefix && session.name.startsWith(prefix) ? session.name.slice(prefix.length) : session.name;
}
