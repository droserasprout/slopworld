//! Workspace binding and shared modal entry points for session actions.

import type { AppContext } from "../../app/context";
import type { SessionAction } from "../../app/services/sessions";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { resumableAgent } from "../../sidebar/agents/agentModel";
import { fail } from "../../ui/kit/failure";
import { showAlert } from "../../ui/kit/prompts";
import { groups } from "../../workspace/layout";

export function openTerminal(app: AppContext, name: string): void {
  app.workspace.open("terminal", { session: name }, { reuseBy: ["session"] });
}

export function retargetTerminals(app: AppContext, from: string, to: string): void {
  const layout = app.workspace.layout.get();
  if (!layout) return;
  for (const group of groups(layout)) {
    for (const pane of group.panes) {
      if (pane.view === "terminal" && pane.props.session === from) {
        app.workspace.setProps(pane.id, { ...pane.props, session: to });
      }
    }
  }
}

export function showActionError(title: string, error: unknown): void {
  fail(title, error);
}

export function canAct(session: SessionView, action: SessionAction): boolean {
  const alive = session.runtime?.alive === true;
  const restartable = session.host
    ? !!session.project && !session.intent && !session.launch?.cmd
    : !session.ephemeral && !session.worker?.enabled;
  switch (action) {
    case "start":
      return !alive && restartable;
    case "stop":
      return alive;
    case "restart":
      return alive && restartable;
    case "resume":
      return resumableAgent(session);
  }
}

export function runSessionAction(app: AppContext, session: SessionView, action: SessionAction): void {
  if (action === "resume" && (!resumableAgent(session) || app.services.sessions.busy(session.name))) return;
  void app.services.sessions
    .action(session, action)
    .then((result) => {
      if (result && action === "resume") openTerminal(app, result.name);
    })
    .catch((error) => {
      if (action === "stop") showActionError(`Could not stop ${session.name}`, error);
      else
        showAlert({
          title: "Session failed to start",
          message: `Could not start '${session.name}':\n${describeError(error)}`,
          danger: true,
        });
    });
}
