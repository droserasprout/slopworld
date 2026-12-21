//! Library draft validation and the fields sent for each item kind.

import type { LibraryItem } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";

export type LibraryDraft = Pick<
  LibraryItem,
  "name" | "kind" | "link" | "mode" | "text" | "command" | "host" | "agentTemplate" | "project"
>;
export function libraryRequest(draft: LibraryDraft): RequestOf<"library", "POST"> {
  const name = draft.name?.trim();
  if (!name) throw new Error("Enter a Library item name.");
  const body = { name, kind: draft.kind, link: "project" };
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
