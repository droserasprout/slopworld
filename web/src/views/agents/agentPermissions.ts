//! The permission levels the editor offers and what an unset permission means. The daemon's
//! `config/permissions.rs` decides; the values here only have to show what it will do.

import type { SessionDraft } from "../../app/services/sessions";
import type { Segment } from "../../ui/kit/Segmented";

type Permissions = NonNullable<SessionDraft["permissions"]>;
export type PermissionKey =
  | "boardAccess"
  | "boards"
  | "followup"
  | "cancel"
  | "terminal"
  | "lifecycle"
  | "delete"
  | "spawn"
  | "worktrees"
  | "land"
  | "flows";
interface PermissionField {
  readonly key: PermissionKey;
  readonly label: string;
  readonly options: readonly Segment[];
  readonly tip?: string;
}

const agents: readonly Segment[] = [
  { value: "deny", label: "Deny" },
  { value: "own_workers", label: "Own workers", tip: "Only workers this agent started itself" },
  { value: "project_agents", label: "Project", tip: "Every agent of its project" },
  { value: "all_agents", label: "All", tip: "Every agent of every project" },
];
const projects: readonly Segment[] = [
  { value: "deny", label: "Deny" },
  { value: "project", label: "Project", tip: "Only in its own project" },
  { value: "all", label: "All", tip: "In every project" },
];
const access: readonly Segment[] = ["Off", "Read", "Write", "Admin"].map((label) => ({
  value: label.toLowerCase(),
  label,
}));

const boards: readonly Segment[] = projects.filter(({ value }) => value !== "deny");

/** The rows of the Permissions tab, in order. */
export const permissionFields: readonly PermissionField[] = [
  { key: "boardAccess", label: "Board access", options: access },
  { key: "boards", label: "Visible boards", options: boards },
  { key: "followup", label: "Send follow-ups", options: agents },
  { key: "cancel", label: "Cancel tasks", options: agents },
  { key: "terminal", label: "Type in terminals", options: agents },
  { key: "lifecycle", label: "Start, stop or restart agents", options: agents },
  { key: "delete", label: "Delete agents", options: agents },
  { key: "spawn", label: "Spawn workers", options: projects, tip: "Workers get no more than this agent’s permissions" },
  { key: "worktrees", label: "Manage worktrees", options: projects },
  {
    key: "land",
    label: "Land worktrees",
    options: projects,
    tip: "Moves the base branch. Needs Manage worktrees; workers never get it",
  },
  {
    key: "flows",
    label: "Manage flows",
    options: projects,
    tip: "Write, change, start and cancel. A changed flow stays off until you approve it",
  },
];

/** What a new agent or template gets. */
const newAgent: Record<PermissionKey, string> = {
  boardAccess: "write",
  boards: "project",
  followup: "project_agents",
  cancel: "project_agents",
  terminal: "project_agents",
  lifecycle: "project_agents",
  delete: "project_agents",
  spawn: "project",
  worktrees: "project",
  land: "project",
  flows: "project",
};

/** What a permission is when others are stated but not it: never the wider default. */
const unstated: Record<PermissionKey, string> = {
  ...newAgent,
  followup: "own_workers",
  cancel: "own_workers",
  terminal: "deny",
  lifecycle: "deny",
  delete: "deny",
  spawn: "deny",
  worktrees: "deny",
  land: "deny",
  flows: "deny",
};

export function permissionLevel(permissions: Permissions | undefined, key: PermissionKey): string {
  return permissions ? permissions[key] || unstated[key] : newAgent[key];
}

/** `permissions` with a change. The first change to a new agent states every default beside it. */
export function withPermissions(permissions: Permissions | undefined, change: Permissions): Permissions {
  return { ...(permissions ?? newAgent), ...change };
}
