//! Per-session actions shared by the sidebar menu, sidebar keys and the stopped pane.
//!
//! The set and its conditions follow the mod's session gizmos (`SessionSelectable`):
//! Terminal and Stop while alive, Start and Resume while stopped; hosts add Label
//! only while alive; configured agents add Edit, Label, Duplicate (with a project)
//! and Remove. Keys are the mod's defaults and apply while the sidebar has focus.

import type { AppContext } from "../../app/context";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { confirmAction, type MenuItem } from "../../ui/kit/overlay";
import { openLabelDialog } from "./SessionDialogs";
import { openSessionEditor } from "./SessionEditor";
import { openAssignmentDialog, openWorkerDialog } from "./TaskDialogs";
import { canAct, openTerminal, runSessionAction, showActionError } from "./sessionUi";
import { openTaskConversation } from "./TaskViews";

export interface SessionCommand {
  readonly id: string;
  readonly label: string;
  /** Sidebar key, as `KeyboardEvent.key`. */
  readonly key?: string;
  readonly danger?: boolean;
  readonly disabled?: boolean;
  readonly description: string;
  run(): void;
}

export function removeSession(app: AppContext, session: SessionView): void {
  const action = session.host ? "Remove shell" : "Delete agent";
  const message = session.host
    ? `Remove ${session.name} and end its shell if it is running?`
    : `Delete ${session.name}? This stops it and moves its private state to trash, recoverable for 14 days.`;
  confirmAction(action, message, action, () => {
    void app.services.sessions.remove(session).catch((error) => showActionError(action, error));
  }, true);
}

function confirmStop(app: AppContext, session: SessionView): void {
  confirmAction("Stop session",
    `Stop ${session.name}? This ends its tmux session and interrupts current work.`,
    "Stop", () => runSessionAction(app, session, "stop"), true);
}

function isEditable(session: SessionView): boolean {
  return !session.ephemeral && !session.host && !session.worker?.enabled;
}

function isRemovable(session: SessionView): boolean {
  return isEditable(session) || session.host || session.worker?.durable === true;
}

export function sessionCommands(app: AppContext, session: SessionView): SessionCommand[] {
  const alive = session.runtime?.alive === true;
  const commands: SessionCommand[] = [];
  if (alive) {
    commands.push(
      { id: "terminal", label: "Terminal", key: "t", description: `Open the terminal for ${session.name}.`,
        run: () => openTerminal(app, session.name) },
      { id: "stop", label: "Stop", key: "s", danger: true, description: `Stop ${session.name}.`,
        run: () => confirmStop(app, session) },
    );
  } else {
    commands.push({ id: "start", label: "Start", key: "s", disabled: !canAct(session, "start"),
      description: `Start ${session.name}.`, run: () => runSessionAction(app, session, "start") });
    if (session.launch?.resumeSupported) {
      commands.push({ id: "resume", label: "Resume", key: "r", disabled: !canAct(session, "resume"),
        description: `Start ${session.name} and resume its last conversation.`,
        run: () => runSessionAction(app, session, "resume") });
    }
  }
  const label: SessionCommand = { id: "label", label: "Label", key: "l",
    description: session.label ? `Change or remove ${session.name}'s fixed label.` : `Set a fixed label for ${session.name}.`,
    run: () => openLabelDialog(session) };
  if (session.host) {
    if (alive) commands.push(label);
  } else {
    if (isEditable(session) || session.worker?.enabled) {
      commands.push({ id: "edit", label: "Edit", key: "e", description: `Edit ${session.name}: name, project, command, or sandbox.`,
        run: () => openSessionEditor(session) });
    }
    commands.push(label);
    if (isEditable(session) && session.project) {
      commands.push({ id: "duplicate", label: "Duplicate", key: "d",
        description: `Duplicate ${session.name} as a new agent in ${session.project}.`,
        run: () => openSessionEditor(session, "duplicate") });
    }
  }
  if (isRemovable(session)) {
    commands.push({ id: "remove", label: session.host ? "Remove shell" : "Remove", key: "Delete", danger: true,
      disabled: !session.host && alive,
      description: session.host ? `Remove ${session.name}.` : `Remove ${session.name} and its private state.`,
      run: () => removeSession(app, session) });
  }
  return commands;
}

export function openSession(app: AppContext, name: string, newTab: boolean): void {
  if (newTab) app.workspace.open("terminal", { session: name });
  else app.workspace.show("terminal", { session: name });
}

/** Context menu: open, lifecycle, the shared commands, then assignment. */
export function sessionMenuItems(app: AppContext, session: SessionView): MenuItem[] {
  const commands = sessionCommands(app, session).filter(({ id }) => id !== "terminal");
  const lifecycle = new Set(["start", "stop", "resume"]);
  const items: MenuItem[] = [
    { label: "Open", detail: "T", run: () => openTerminal(app, session.name) },
    { label: "Open in new tab", run: () => openSession(app, session.name, true) },
    { separator: true, label: "" },
    ...commands.filter(({ id }) => lifecycle.has(id)).map(toItem),
  ];
  if (canAct(session, "restart")) items.push({ label: "Restart", run: () => runSessionAction(app, session, "restart") });
  items.push({ separator: true, label: "" }, ...commands.filter(({ id }) => !lifecycle.has(id)).map(toItem));
  if (!session.host && !session.ephemeral) {
    items.push({ label: "Delegate task", run: () => openAssignmentDialog(session.name) });
  }
  if (!session.host && session.project) {
    items.push({ label: "Spawn worker", run: () => openWorkerDialog(session.project, session.name) });
  }
  const taskId = session.worker?.taskId;
  if (taskId) items.push({ separator: true, label: "" }, { label: "Open assignment", run: () => openTaskConversation(app, taskId) });
  return items;
}

function toItem(command: SessionCommand): MenuItem {
  return {
    label: command.label,
    detail: command.key === "Delete" ? "Del" : command.key?.toUpperCase(),
    disabled: command.disabled,
    danger: command.danger,
    run: command.run,
  };
}

/** Run the command bound to a sidebar key; returns whether one ran. */
export function runSessionKey(app: AppContext, session: SessionView, key: string): boolean {
  const wanted = key.length === 1 ? key.toLowerCase() : key;
  const command = sessionCommands(app, session).find((item) => item.key === wanted);
  if (!command || command.disabled) return false;
  command.run();
  return true;
}
