//! Library draft validation and the fields sent for each item kind.

import type { LibraryItem } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";

export type LibraryDraft = Pick<
  LibraryItem,
  "name" | "kind" | "link" | "mode" | "text" | "command" | "host" | "agentTemplate" | "project"
>;
export type TimerDraft = RequestOf<"timerPreview", "POST">;

export function calendarFields(timer: TimerDraft): { days: string; time: string } {
  if (timer.trigger !== "calendar") return { days: "Mon..Fri", time: "09:00" };
  const parts = (timer.schedule ?? "").trim().split(/\s+/).filter(Boolean);
  return { days: parts.length > 1 ? parts[0]! : "*", time: parts.at(-1) ?? "09:00" };
}

export function libraryRequest(draft: LibraryDraft, timer: TimerDraft): RequestOf<"library", "POST"> {
  const name = draft.name?.trim();
  if (!name) throw new Error("Enter a Library item name.");
  const body = { name, kind: draft.kind, link: "project" };
  if (draft.kind === "timer") return { ...body, timer };
  if (draft.kind === "fa") {
    if (!draft.command?.trim()) throw new Error("Enter a file action command.");
    return { ...body, command: draft.command, mode: draft.mode };
  }
  if (!draft.text?.trim()) throw new Error("Enter text to send.");
  const { agentTemplate, command, host, link, project, text } = draft;
  if (draft.kind === "shell" && !host && !agentTemplate) throw new Error("Choose Host or an agent template.");
  if (draft.kind === "prompt" && !host && !agentTemplate) return { ...body, link: "ask", text };
  if (link === "project" && !project?.trim()) throw new Error("Choose a project or a way to choose one at run time.");
  return {
    ...body,
    text,
    host,
    agentTemplate,
    command: command || undefined,
    link,
    project: link === "ask" ? undefined : project,
  };
}
