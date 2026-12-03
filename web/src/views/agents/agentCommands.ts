import type { AppContext } from "../../app/context";
import type { Command } from "../../workspace/commands";
import { openLabelDialog, openShellDialog, openTrashDialog } from "./SessionDialogs";
import { openSessionEditor } from "./SessionEditor";
import { removeSession } from "./sessionActions";
import { canAct, runSessionAction } from "./sessionUi";
import { openAssignmentDialog, openWorkerDialog } from "./TaskDialogs";
import { openTaskFeed } from "./TaskViews";

export function agentCommands(app: AppContext): Command[] {
  const focused = () => {
    const pane = app.workspace.focusedPane();
    if (pane?.view === "terminal") {
      return app.services.sessions.catalog.value.get()?.find(({ name }) => name === pane.props.session);
    }
  };
  const editable = () => {
    const session = focused();
    return !!session && !session.ephemeral && !session.host && !session.worker?.enabled;
  };
  return [
    { id: "session.new.agent", title: "New agent", category: "Sessions", run: () => openSessionEditor() },
    { id: "session.new.shell", title: "New host shell", category: "Sessions", run: () => openShellDialog() },
    { id: "session.trash", title: "Open agent trash", category: "Sessions", run: openTrashDialog },
    { id: "session.edit", title: "Edit or rename focused agent", category: "Sessions", enabled: editable,
      run: () => { const session = focused(); if (session) openSessionEditor(session); } },
    { id: "session.duplicate", title: "Duplicate focused agent", category: "Sessions", enabled: editable,
      run: () => { const session = focused(); if (session) openSessionEditor(session, "duplicate"); } },
    { id: "session.label", title: "Change focused session label", category: "Sessions", enabled: () => !!focused(),
      run: () => { const session = focused(); if (session) openLabelDialog(session); } },
    { id: "session.delete", title: "Delete focused session", category: "Sessions", enabled: () => {
      const session = focused();
      return !!session && (session.host || (!session.ephemeral && !session.runtime?.alive));
    }, run: () => { const session = focused(); if (session) removeSession(app, session); } },
    ...(["start", "stop", "restart", "resume"] as const).map((action): Command => ({
      id: `session.${action}`, title: `${action[0]?.toUpperCase()}${action.slice(1)} focused session`, category: "Sessions",
      enabled: () => { const session = focused(); return !!session && canAct(session, action); },
      run: () => { const session = focused(); if (session) runSessionAction(app, session, action); },
    })),
    { id: "tasks.feed", title: "Open task feed", category: "Tasks", run: () => openTaskFeed(app) },
    { id: "tasks.assign", title: "Delegate task", category: "Tasks", run: () => openAssignmentDialog() },
    { id: "tasks.worker", title: "Spawn worker", category: "Tasks", run: () => openWorkerDialog() },
  ];
}
