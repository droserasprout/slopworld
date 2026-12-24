//! The shell's screens, shared by the top bar and the bottom bar of a narrow screen: their
//! commands, badges and which one is on show.

import { createMemo, onSettled } from "solid-js";
import { useApp } from "../../app/context";
import type { FlowsReply } from "../../protocol/gen/slopworld_pb";
import { inCode, type PaneRef } from "../../workspace/layout";
import type { IconSlot } from "../kit/Icon";
import { useValue } from "../reactive";

type ScreenId = "queue" | "board" | "flows" | "code" | "library";

export interface ScreenLink {
  readonly id: ScreenId;
  readonly title: string;
  readonly icon: IconSlot;
  readonly command: string;
}

export const SCREEN_LINKS: readonly ScreenLink[] = [
  { id: "queue", title: "Queue", icon: "inbox", command: "inbox.toggle" },
  { id: "board", title: "Board", icon: "board", command: "board.toggle" },
  { id: "flows", title: "Flows", icon: "flows", command: "flows.toggle" },
  { id: "code", title: "Code", icon: "git", command: "sidebar.files" },
  { id: "library", title: "Library", icon: "library", command: "sidebar.library" },
];

const OWNERS: Readonly<Record<string, ScreenId>> = {
  inbox: "queue",
  tasks: "queue",
  task: "queue",
  board: "board",
  flows: "flows",
  flow: "flows",
  run: "flows",
  library: "library",
  projects: "library",
};

/** The screen a pane belongs to; none for a terminal or a file beside one. */
export function screenOf(pane: PaneRef | null): ScreenId | undefined {
  if (!pane) return undefined;
  return inCode(pane) ? "code" : OWNERS[pane.view];
}

/** Runs parked on a decision, over every listed flow. */
export function runsNeedingYou(reply: FlowsReply | null): number {
  return (reply?.flows ?? []).reduce((sum, flow) => sum + flow.needsYou, 0);
}

/** What each screen's badge says, followed for the shell's life. */
export function useScreenNav() {
  const app = useApp();
  const { inbox, flows } = app.services;
  const layout = useValue(app.workspace.layout);
  const focused = useValue(app.workspace.focused);
  const waiting = useValue(inbox.count);
  const list = useValue(flows.list.value);
  const unsaved = useValue(app.workspace.unsaved);
  onSettled(() => inbox.retain());
  onSettled(() => flows.watch());
  const current = createMemo(() => (layout(), focused(), screenOf(app.workspace.focusedPane())));
  /** Queue counts what waits; Flows and Code only show that something does. */
  const badge = (id: ScreenId): { text: string; tip: string } | undefined => {
    if (id === "queue" && waiting())
      return { text: waiting() > 99 ? "99+" : String(waiting()), tip: `${waiting()} waiting` };
    const runs = id === "flows" ? runsNeedingYou(list()) : 0;
    if (runs) return { text: "", tip: runs === 1 ? "1 run needs you" : `${runs} runs need you` };
    if (id === "code" && unsaved().size) return { text: "", tip: "Unsaved changes" };
    return undefined;
  };
  return { current, badge };
}
