//! Per-session actions shared by the sidebar menu, sidebar keys and the stopped pane.

import type { AppContext } from "../../app/context";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { duplicableAgent, editableAgent, savedAgent, shellAgent } from "../../sidebar/agents/agentModel";
import { SessionFace } from "../../ui/faces/SessionFace";
import { Icon } from "../../ui/kit/Icon";
import { confirmAction, type MenuItem, menuGroups, openMenu, openMenuUnder } from "../../ui/kit/overlay";
import { confirmSubmission } from "../../ui/kit/prompts";
import { openAgentStorage } from "../settings/SettingsView";
import { openLabelDialog } from "./SessionDialogs";
import { openSessionEditor } from "./SessionEditor";
import { canAct, openTerminal, runSessionAction, showActionError } from "./sessionUi";
import { openWorkerDialog } from "./TaskDialogs";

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
    // A worker's identity belongs to its task: only the menu and palette edit workers.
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

/** The `agent.key.*` command behind a session command, where the names differ. */
const KEY_COMMANDS: Readonly<Record<string, string>> = { start: "toggle", stop: "toggle" };

/**
 * A session's menu: what opens it or adds to it, then its settings, then what ends it. Rows
 * show the sidebar key that does the same, and take it while the menu is open.
 */
export function sessionMenuItems(app: AppContext, session: SessionView): MenuItem[] {
  const alive = !!session.runtime?.alive;
  const commands = sessionCommands(app, session);
  const keyed = (id: string, item: MenuItem): MenuItem => {
    const command = commands.find((each) => each.id === id && !each.disabled);
    const [chord] = app.commands.keysFor(`agent.key.${KEY_COMMANDS[id] ?? id}`);
    return command && chord ? { ...item, chord, onKey: () => command.run() } : item;
  };
  const open: MenuItem[] = [];
  if (!alive) {
    open.push(keyed("start", { label: "Start", icon: "play", run: () => runSessionAction(app, session, "start") }));
    if (session.launch?.resumeSupported)
      open.push(
        keyed("resume", {
          label: "Resume",
          icon: "refresh",
          disabled: !canAct(session, "resume") || app.services.sessions.busy(session.name),
          run: () => runSessionAction(app, session, "resume"),
        }),
      );
  }
  open.push(
    keyed("terminal", {
      label: "Terminal",
      icon: "terminal",
      disabled: !alive,
      run: () => openTerminal(app, session.name),
    }),
  );
  if (!session.host && session.project)
    open.push({
      label: "Spawn worker",
      icon: "person",
      run: () => openWorkerDialog(session.project, session.name),
    });
  if (shellAgent(session)) open.push({ label: "Shell", icon: "command", run: () => openAgentShell(app, session) });

  const settings: MenuItem[] = [
    keyed("label", { label: "Edit label", icon: "comment", run: () => openLabelDialog(session) }),
  ];
  if (editableAgent(session))
    settings.push(keyed("edit", { label: "Edit", icon: "edit", run: () => openSessionEditor(session) }));
  if (duplicableAgent(session))
    settings.push(
      keyed("duplicate", {
        label: "Duplicate",
        icon: "open_files",
        run: () => openSessionEditor(session, "duplicate"),
      }),
    );
  if (savedAgent(session))
    settings.push({ label: "Storage", icon: "files", run: () => openAgentStorage(app, session.name) });

  const end: MenuItem[] = [];
  if (alive)
    end.push(
      keyed("stop", {
        label: "Stop",
        icon: "stop",
        danger: true,
        run: () => runSessionAction(app, session, "stop"),
      }),
    );
  if (session.host || savedAgent(session))
    // The daemon refuses to delete a running agent; the menu offers it and reports the refusal.
    end.push(keyed("remove", { label: "Remove", icon: "trash", danger: true, run: () => removeSession(app, session) }));
  return menuGroups(open, settings, end);
}

/** A session's menu at a point or under a button; on a narrow screen, a sheet that names the session. */
export function openSessionMenu(app: AppContext, session: SessionView, at: Element | { x: number; y: number }): void {
  const { worker } = session;
  const sheet = () => (
    <>
      {session.host ? <Icon slot="terminal" /> : <SessionFace session={session} />}
      <b>{session.name}</b>
      <span class="muted">{worker?.enabled && worker.parent ? `worker of ${worker.parent}` : session.project}</span>
    </>
  );
  const items = sessionMenuItems(app, session);
  if (at instanceof Element) openMenuUnder(at, items, { sheet });
  else openMenu(at.x, at.y, items, { sheet });
}

/** Run the command bound to a sidebar key; returns whether one ran. */
export function runSessionKey(app: AppContext, session: SessionView, key: string): boolean {
  const wanted = key.length === 1 ? key.toLowerCase() : key;
  const command = sessionCommands(app, session).find((item) => item.key === wanted);
  if (!command || command.disabled) return false;
  command.run();
  return true;
}
