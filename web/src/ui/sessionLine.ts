//! How a terminal pane names its session, in its header and in a narrow screen's top bar.

import { useApp } from "../app/context";
import { rowSummary } from "../sidebar/agents/agentModel";
import { useValue } from "./reactive";

export function useSessionLine(name: () => string | undefined) {
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  const live = useValue(app.hub.terminalTitles);
  const listed = useValue(app.hub.listedTitles);
  const health = useValue(app.hub.health);
  const scopes = useValue(app.services.projects.knownScopes);
  const session = () => sessions().find((each) => each.name === name());
  const title = () => {
    const current = session();
    if (!current) return "";
    return rowSummary(current, health()?.hostname ?? "", live().get(current.name) || listed().get(current.name));
  };
  /** A host shell or errand outside the main checkout names its checkout. */
  const checkout = () => {
    const current = session();
    if (!current || !(current.host || current.ephemeral) || !current.worktree || current.worktree === "main") return "";
    return (
      scopes().find(({ project, worktree }) => project === current.project && worktree === current.worktree)?.name ??
      current.worktree
    );
  };
  return { session, title, checkout };
}
