//! The permission levels the editor offers and what an unset permission means. The daemon's
//! `config/permissions.rs` decides; the values here only have to show what it will do.

import type { SessionDraft } from "../../app/services/sessions";
import type { Segment } from "../../ui/kit/Segmented";

type Permissions = NonNullable<SessionDraft["permissions"]>;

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
const boards: readonly Segment[] = ["Off", "Read", "Write", "Admin"].map((label) => ({
  value: label.toLowerCase(),
  label,
}));

export const permissionFields = [
  { key: "boardAccess", label: "Board access", options: boards },
  { key: "followup", label: "Send follow-ups", options: agents },
  { key: "cancel", label: "Cancel tasks", options: agents },
  { key: "terminal", label: "Type in terminals", options: agents },
  { key: "lifecycle", label: "Start, stop or restart agents", options: agents },
  { key: "delete", label: "Delete agents", options: agents },
  { key: "worktrees", label: "Manage worktrees", options: projects },
  { key: "land", label: "Land worktrees (moves the base branch)", options: projects },
  { key: "flows", label: "Flows (write, change, start and cancel)", options: projects },
] as const;
export type PermissionKey = (typeof permissionFields)[number]["key"];

/** What a new agent or template gets. */
const newAgent: Record<PermissionKey, string> = {
  boardAccess: "write",
  followup: "project_agents",
  cancel: "project_agents",
  terminal: "project_agents",
  lifecycle: "project_agents",
  delete: "project_agents",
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
