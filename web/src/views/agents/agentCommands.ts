//! Agent pickers mirror CommandPalette.Commands and CommandPalette.Submenus.
import type { AppContext } from "../../app/context";
import { visibleAgentState } from "../../app/services/sessions";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import {
  duplicableAgent,
  editableAgent,
  resumableAgent,
  savedAgent,
  shellAgent,
} from "../../sidebar/agents/agentModel";
import { statusChoices } from "../../sidebar/agents/statusChoices";
import { openPaletteAt } from "../../ui/CommandPalette";
import { fail } from "../../ui/kit/failure";
import type { Command, CommandChoice } from "../../workspace/commands";
import { openAgentStorage } from "../settings/SettingsView";
import { openLabelDialog } from "./SessionDialogs";
import { openSessionEditor } from "./SessionEditor";
import {
  openAgentShell,
  removeSession,
  resetPrivateState,
  type SessionCommand,
  sessionCommands,
} from "./sessionActions";
import { openTerminal, runSessionAction } from "./sessionUi";
import { openAssignmentDialog, openWorkerDialog } from "./TaskDialogs";

export function agentCommands(app: AppContext): Command[] {
  const { catalog } = app.services.sessions;
  const picker = (
    id: string,
    title: string,
    include: (s: SessionView) => boolean,
    empty: string,
    act: (s: SessionView) => void,
  ): Command => {
    const children = (): CommandChoice[] => {
      const rows = (catalog.value.get() ?? []).filter(include).map((session) => ({
        label: `${session.name}  (${visibleAgentState(session)})  -  ${session.project}`,
        run: () => {
          const current = catalog.value
            .get()
            ?.find((s) => s.name === session.name && s.launch?.stateId === session.launch?.stateId);
          if (current && include(current)) act(current);
          else fail(title, "The session has changed. Select it again to retry.");
        },
      }));
      return rows.length ? rows : [{ label: empty, enabled: () => false }];
    };
    return {
      id: `agent.${id}`,
      title,
      category: "Agent",
      children,
      run: () => openPaletteAt(app, { title: `Agent: ${title}`, command: `agent.${id}`, entries: children }),
    };
  };
  // CommandPalette.AgentsSub: by visible state, temporary sessions excluded.
  const live = (s: SessionView) => !s.ephemeral && visibleAgentState(s) !== "down";
  const down = (s: SessionView) => !s.ephemeral && visibleAgentState(s) === "down";
  const noState = "(no agents in that state)";
  const statuses = () =>
    statusChoices(app.services.preferences).map((choice) => ({
      label: choice.label,
      checked: choice.checked(),
      run: choice.run,
    }));
  return [
    picker("terminal", "Open Terminal", live, noState, (s) => openTerminal(app, s.name)),
    picker("start", "Start", down, noState, (s) => runSessionAction(app, s, "start")),
    picker("stop", "Stop", live, noState, (s) => runSessionAction(app, s, "stop")),
    picker("restart", "Restart", live, noState, (s) => runSessionAction(app, s, "restart")),
    picker(
      "resume",
      "Resume",
      (s) => resumableAgent(s) && !app.services.sessions.busy(s.name),
      "(no agents available to resume)",
      (s) => runSessionAction(app, s, "resume"),
    ),
    picker("edit", "Edit", editableAgent, "(no editable agents)", openSessionEditor),
    picker("duplicate", "Duplicate", duplicableAgent, "(no agents with a project)", (s) =>
      openSessionEditor(s, "duplicate"),
    ),
    picker("delete", "Delete", savedAgent, "(no agents)", (s) => removeSession(app, s)),
    picker("label", "Label", savedAgent, "(no agents)", openLabelDialog),
    picker("shell", "Shell", shellAgent, "(no saved agents with a project)", (s) => openAgentShell(app, s)),
    picker("delegate-task", "Delegate task", savedAgent, "(no agents)", (s) => openAssignmentDialog(s.name)),
    picker("reset-state", "Reset private state", savedAgent, "(no agents)", (s) => resetPrivateState(app, s)),
    picker("storage", "Open Storage", savedAgent, "(no agents)", (s) => openAgentStorage(app, s.name)),
    ...sessionKeys(app),
    { id: "agents.refresh", category: "Agents", title: "Refresh", group: "Refresh", run: () => void catalog.refresh() },
    {
      id: "view.agent-status",
      category: "View",
      title: "Filter Agents by Status",
      children: statuses,
      run: () => openPaletteAt(app, { title: "View: Filter Agents by Status", entries: statuses }),
    },
    { id: "tasks.assign", title: "Delegate task", category: "Tasks", run: () => openAssignmentDialog() },
    { id: "tasks.worker", title: "Spawn worker", category: "Tasks", run: () => openWorkerDialog() },
  ];
}

/**
 * Sidebar session keys (T, S, R, E, D, L, Delete). Rebindable like every command, but only live while the workspace tree
 * has focus, so they never take a letter from a field or a terminal.
 */
function sessionKeys(app: AppContext): Command[] {
  const target = (): SessionView | undefined => {
    const name = app.sidebar.treeSession.get();
    if (!name || !document.activeElement?.closest(".node-tree")) return;
    return app.services.sessions.catalog.value.get()?.find((session) => session.name === name);
  };
  const action = (pick: (commands: SessionCommand[]) => SessionCommand | undefined) => {
    const session = target();
    const command = session && pick(sessionCommands(app, session));
    return command && !command.disabled ? command : undefined;
  };
  const key = (id: string, title: string, chord: string, ...ids: string[]): Command => {
    const pick = (commands: SessionCommand[]) => commands.find((command) => ids.includes(command.id));
    return {
      id: `agent.key.${id}`,
      title,
      category: "Agent",
      hidden: true,
      keys: [chord],
      enabled: () => !!action(pick),
      run: () => action(pick)?.run(),
    };
  };
  return [
    key("terminal", "Open agent terminal", "T", "terminal"),
    key("toggle", "Start/stop agent", "S", "start", "stop"),
    key("resume", "Resume agent conversation", "R", "resume"),
    key("edit", "Edit selected agent", "E", "edit"),
    key("duplicate", "Duplicate selected agent", "D", "duplicate"),
    key("label", "Label selected session", "L", "label"),
    key("remove", "Remove selected agent", "Delete", "remove"),
  ];
}
