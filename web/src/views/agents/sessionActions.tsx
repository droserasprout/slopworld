//! Per-session actions shared by the sidebar menu, sidebar keys and the stopped pane.
//!
//! The set and its conditions:
//! Terminal and Stop while alive, Start and Resume while stopped; hosts add Label
//! only while alive; other sessions add Label, configured non-worker agents Edit,
//! non-workers with a project Duplicate. Every session ends with Remove. Keys are
//! rebindable and apply while the sidebar has focus.

import type { AppContext } from "../../app/context";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { duplicableAgent, editableAgent, savedAgent, shellAgent } from "../../sidebar/agents/agentModel";
import { confirmAction, type MenuItem } from "../../ui/kit/overlay";
import { confirmSubmission } from "../../ui/kit/prompts";
import { openAgentStorage } from "../settings/SettingsView";
import { openLabelDialog } from "./SessionDialogs";
import { openSessionEditor } from "./SessionEditor";
import { canAct, openTerminal, runSessionAction, showActionError } from "./sessionUi";
import { openAssignmentDialog, openWorkerDialog } from "./TaskDialogs";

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
    ? `Remove terminal '${session.name}'? This kills its tmux pane and forgets the saved sidebar tab.`
    : `Remove session '${session.name}'? This drops it from config.toml and moves its private state to recoverable trash for 14 days.`;
  confirmSubmission(action, message, () => app.services.sessions.remove(session));
}

export function confirmStop(app: AppContext, session: SessionView): void {
  confirmAction(
    "Stop session",
    `Stop '${session.name}'? This closes the tmux session. The current work in that session will end.`,
    "Stop",
    () => runSessionAction(app, session, "stop"),
    true,
  );
}

export function openAgentShell(app: AppContext, session: SessionView): void {
  void app.services.sessions
    .agentShell(session)
    .then((shell) => openTerminal(app, shell.name))
    .catch((error) => showActionError("Open agent shell", error));
}

export function resetPrivateState(app: AppContext, session: SessionView): void {
  confirmSubmission(
    "Reset private state",
    `Reset private state for '${session.name}'? This stops the agent and gives its tools a fresh state on next start. The old state stays recoverable for 14 days.`,
    () => app.services.sessions.resetState(session),
  );
}

export function sessionCommands(app: AppContext, session: SessionView): SessionCommand[] {
  const alive = session.runtime?.alive === true;
  const commands: SessionCommand[] = [];
  if (alive) {
    commands.push(
      {
        id: "terminal",
        label: "Terminal",
        key: "t",
        description: `Open the terminal for ${session.name}.`,
        run: () => openTerminal(app, session.name),
      },
      {
        id: "stop",
        label: "Stop",
        key: "s",
        danger: true,
        description: `Stop ${session.name}.`,
        run: () => confirmStop(app, session),
      },
    );
  } else {
    commands.push({
      id: "start",
      label: "Start",
      key: "s",
      disabled: !canAct(session, "start"),
      description: `Start ${session.name}.`,
      run: () => runSessionAction(app, session, "start"),
    });
    if (session.launch?.resumeSupported) {
      commands.push({
        id: "resume",
        label: "Resume",
        key: "r",
        disabled: !canAct(session, "resume") || app.services.sessions.busy(session.name),
        description: `Start ${session.name} and resume its last conversation.`,
        run: () => runSessionAction(app, session, "resume"),
      });
    }
  }
  const label: SessionCommand = {
    id: "label",
    label: "Label",
    key: "l",
    description: session.label
      ? `Change or remove ${session.name}'s fixed label.`
      : `Set a fixed label for ${session.name}.`,
    run: () => openLabelDialog(session),
  };
  if (session.host) {
    if (alive) commands.push(label);
  } else {
    // `SessionGizmoEligibility.CanEdit`: a worker's identity belongs to its task, so
    // only the menu and the palette edit workers.
    if (savedAgent(session) && !session.worker?.enabled) {
      commands.push({
        id: "edit",
        label: "Edit",
        key: "e",
        description: `Edit ${session.name}: name, project, command, or sandbox.`,
        run: () => openSessionEditor(session),
      });
    }
    commands.push(label);
    if (duplicableAgent(session)) {
      commands.push({
        id: "duplicate",
        label: "Duplicate",
        key: "d",
        description: `Duplicate ${session.name} as a new agent in ${session.project}.`,
        run: () => openSessionEditor(session, "duplicate"),
      });
    }
  }
  // The mod's grid ends with Remove for every session, so stopped workers and errands
  // can be removed from their pane and with Delete. The daemon refuses a running agent.
  commands.push({
    id: "remove",
    label: session.host ? "Remove shell" : "Remove",
    key: "Delete",
    danger: true,
    disabled: !session.host && alive,
    description: session.host ? `Remove ${session.name}.` : `Remove ${session.name} and its private state.`,
    run: () => removeSession(app, session),
  });
  return commands;
}

export function openSession(app: AppContext, name: string, newTab: boolean): void {
  if (newTab) app.workspace.open("terminal", { session: name });
  else app.workspace.show("terminal", { session: name });
}

/** Sidebar.Menus.RowMenu has different ordering and actions from the stopped grid. */
export function sessionMenuItems(app: AppContext, session: SessionView): MenuItem[] {
  const alive = !!session.runtime?.alive;
  const action = alive ? "stop" : "start";
  const items: MenuItem[] = [{ label: alive ? "Stop" : "Start", run: () => runSessionAction(app, session, action) }];
  if (!alive && session.launch?.resumeSupported) {
    items.push({
      label: "Resume",
      disabled: !canAct(session, "resume") || app.services.sessions.busy(session.name),
      run: () => runSessionAction(app, session, "resume"),
    });
  }
  items.push(
    { label: "Terminal", disabled: !alive, run: () => openTerminal(app, session.name) },
    { label: "Edit label", run: () => openLabelDialog(session) },
  );
  if (savedAgent(session)) items.push({ label: "Delegate task", run: () => openAssignmentDialog(session.name) });
  if (!session.host && session.project) {
    items.push({ label: "Spawn worker", run: () => openWorkerDialog(session.project, session.name) });
  }
  if (editableAgent(session)) items.push({ label: "Edit", run: () => openSessionEditor(session) });
  if (duplicableAgent(session)) items.push({ label: "Duplicate", run: () => openSessionEditor(session, "duplicate") });
  if (shellAgent(session)) items.push({ label: "Shell", run: () => openAgentShell(app, session) });
  if (savedAgent(session)) items.push({ label: "Storage", run: () => openAgentStorage(app, session.name) });
  if (session.host || savedAgent(session)) {
    // The daemon refuses to delete a running agent; the menu offers it and reports the refusal.
    items.push({ label: "Remove", run: () => removeSession(app, session) });
  }
  return items;
}

/** Run the command bound to a sidebar key; returns whether one ran. */
export function runSessionKey(app: AppContext, session: SessionView, key: string): boolean {
  const wanted = key.length === 1 ? key.toLowerCase() : key;
  const command = sessionCommands(app, session).find((item) => item.key === wanted);
  if (!command || command.disabled) return false;
  command.run();
  return true;
}
