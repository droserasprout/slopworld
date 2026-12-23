//! How a run's times, waits and JSON read in lists and on its page.

import { compactAge } from "../../app/services/tasks";
import type { FlowCallView } from "../../protocol/gen/slopworld_pb";

/** A JSON text, indented; text that is not JSON shows as it is. */
export function prettyJson(text: string): string {
  if (!text) return "";
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

/** How long a call took, or has been running. */
export function callDuration(call: Pick<FlowCallView, "startedMs" | "finishedMs">, nowMs = Date.now()): string {
  if (!call.startedMs) return "";
  const end = call.finishedMs === undefined ? nowMs : Number(call.finishedMs);
  const seconds = Math.max(0, Math.round((end - Number(call.startedMs)) / 1000));
  if (seconds < 60) return `${seconds}s`;
  if (seconds < 3600) return seconds % 60 ? `${Math.floor(seconds / 60)}m ${seconds % 60}s` : `${seconds / 60}m`;
  const minutes = Math.floor((seconds % 3600) / 60);
  return minutes ? `${Math.floor(seconds / 3600)}h ${minutes}m` : `${Math.floor(seconds / 3600)}h`;
}

/** When a deadline falls, from now. */
export function deadlineText(deadlineMs: bigint | undefined, nowMs = Date.now()): string | null {
  if (deadlineMs === undefined) return null;
  const left = Number(deadlineMs) - nowMs;
  if (left <= 0) return "deadline passed";
  const age = compactAge(nowMs - left, nowMs);
  return age === "now" ? "times out now" : `times out in ${age}`;
}

/** What a wait is for: the daemon's `task X finished` is a wait for that task. */
export function waitText(waitingOn: string): string {
  return waitingOn.replace(/^(task \S+) finished$/, "$1");
}
