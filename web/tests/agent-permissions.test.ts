// Unset permissions show what the daemon will do with them: a new agent's wide defaults, or
// the narrow value of one left out beside others.
import { expect, test } from "vitest";
import { permissionFields, permissionLevel, withPermissions } from "../src/views/agents/agentPermissions";

const levels = (permissions: Parameters<typeof permissionLevel>[0]) =>
  Object.fromEntries(permissionFields.map(({ key }) => [key, permissionLevel(permissions, key)]));

test("a new agent reaches its project", () => {
  expect(levels(undefined)).toEqual({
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
  });
});

test("the first change to a new agent keeps the other defaults it showed", () => {
  const changed = withPermissions(undefined, { delete: "deny" });
  expect(levels(changed)).toEqual({ ...levels(undefined), delete: "deny" });
  // Stated, not left for the daemon to read as narrow.
  expect(changed).toMatchObject({ terminal: "project_agents", worktrees: "project", land: "project" });
});

test("a permission left out beside others is narrow", () => {
  expect(levels({ boardAccess: "read" })).toMatchObject({
    boardAccess: "read",
    followup: "own_workers",
    delete: "deny",
    spawn: "deny",
    worktrees: "deny",
    land: "deny",
    flows: "deny",
  });
});

test("every level shown is one the row offers", () => {
  for (const permissions of [undefined, {}]) {
    for (const { key, options } of permissionFields) {
      expect(options.map(({ value }) => value)).toContain(permissionLevel(permissions, key));
    }
  }
});
