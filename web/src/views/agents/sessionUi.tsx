//! Workspace binding and shared modal entry points for session actions.

import type { AppContext } from "../../app/context";
import type { SessionAction } from "../../app/services/sessions";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { describeError, splitGuide } from "../../protocol/wire";
import { resumableAgent } from "../../sidebar/agents/agentModel";
import { pickFromSidebar } from "../../sidebar/floating";
import { fail } from "../../ui/kit/failure";
import { showNotice } from "../../ui/kit/notice";
import { openDialog } from "../../ui/kit/overlay";
import { showAlert } from "../../ui/kit/prompts";
import { groups } from "../../workspace/layout";
import { MissingProfile } from "../settings/pages/profiles";

export function openTerminal(app: AppContext, name: string): void {
  const show = () => void app.workspace.open("terminal", { session: name }, { reuseBy: ["session"] });
  // Asked for from the agent list of a narrow screen (its menus, New), which covers the panes.
  if (app.workspace.agentsOpen.get()) pickFromSidebar(app, show);
  else show();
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
    ? !!session.project && !session.launch?.cmd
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

/**
 * Before a start, offer to create the app profile the agent reads when it does not exist
 * yet, then run `next`. Returns false when it asked; the caller does nothing more.
 */
function ensureProfile(app: AppContext, session: SessionView, next: () => void): boolean {
  const profile = session.launch?.profile;
  if (!profile?.missing) return true;
  openDialog(`${profile.label} profile`, (close) => (
    <MissingProfile
      app={{ name: profile.app, label: profile.label }}
      name={profile.name}
      reason={`${session.name} uses the ${profile.label} profile “${profile.name}”, which does not exist yet.`}
      onCreated={() => {
        close();
        void app.hub.refreshSessions(app.hub.generation).then(next, next);
      }}
    />
  ));
  return false;
}

/**
 * Starts an agent the user just saved. Its terminal opens either way: the list folds stopped
 * agents, so one that could not start would otherwise seem lost.
 */
export function startNewAgent(app: AppContext, session: SessionView): void {
  runSessionAction(app, session, "start", () => openTerminal(app, session.name));
}

export function runSessionAction(
  app: AppContext,
  session: SessionView,
  action: SessionAction,
  onStartFailed?: () => void,
): void {
  if (action === "resume" && (!resumableAgent(session) || app.services.sessions.busy(session.name))) return;
  const retry = () => {
    // The refreshed view no longer reports the profile missing.
    const fresh = app.services.sessions.find(session.name);
    if (fresh) runSessionAction(app, fresh, action, onStartFailed);
  };
  if (action !== "stop" && !ensureProfile(app, session, retry)) return;
  if (app.services.sessions.busy(session.name)) {
    showNotice(`${action} of ${session.name} waits for the change before it.`);
  }
  void app.services.sessions
    .action(session, action)
    .then((result) => {
      // A started agent is what the user wants to type into next, wherever it was started from.
      if (action !== "stop") openTerminal(app, result?.name ?? session.name);
    })
    .catch((error) => {
      if (action === "stop") showActionError(`Could not stop ${session.name}`, error);
      else {
        onStartFailed?.();
        // Some errors, such as a missing agent CLI, end with the docs page that fixes them.
        const { text, guide } = splitGuide(describeError(error));
        showAlert({
          title: "Session failed to start",
          message: `Could not start '${session.name}':\n${text}`,
          link: guide ? { href: guide, label: "How to fix this" } : undefined,
          danger: true,
        });
      }
    });
}
