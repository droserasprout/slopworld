//! Agent permission names, choices and defaults, for the permissions form and the Library.

export const scopes = [
  { value: "deny", label: "Deny" },
  { value: "own_workers", label: "Own workers" },
  { value: "project_agents", label: "Project agents" },
];
export const flowScopes = [
  { value: "deny", label: "Deny" },
  { value: "project", label: "Allow" },
];

export const permissionFields = [
  { key: "followup", label: "Send follow-ups", fallback: "own_workers" },
  { key: "cancel", label: "Cancel tasks", fallback: "own_workers" },
  { key: "terminal", label: "Type in terminals", fallback: "deny" },
  { key: "lifecycle", label: "Start, stop or restart agents", fallback: "deny" },
  { key: "delete", label: "Delete agents", fallback: "deny" },
] as const;
export const DEFAULT_BOARD_ACCESS = "write";
