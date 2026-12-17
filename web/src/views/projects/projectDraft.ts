//! Project mount identity and request mapping for the editor.

import type { Mount, Project, ProjectCheck } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";

export type DraftMount = Pick<Mount, "from" | "to" | "mode">;

export function temporaryPath(name: string, preview: { name: string; dir: string }): string {
  return preview.name === name.trim() ? preview.dir : "";
}

function normalize(path: string | undefined): string {
  if (!path) return "";
  const parts = path
    .split("/")
    .filter((part) => part && part !== ".")
    .join("/");
  return path.startsWith("/") ? `/${parts}` : parts || ".";
}

export function isPrimaryMount(project: Pick<Project, "dir" | "expandedDir">, mount: DraftMount): boolean {
  const paths = [normalize(project.dir), normalize(project.expandedDir)].filter(Boolean);
  return paths.includes(normalize(mount.from)) && (paths.includes(normalize(mount.to)) || normalize(mount.to) === ".");
}

/**
 * The whole project for a save, which replaces it. `checks` carries the saved checks
 * through, so an edit of other fields keeps them.
 */
export function projectRequest(
  fields: { name: string; dir: string; temp: boolean; worktreeRoot: string },
  primary: DraftMount | undefined,
  mounts: readonly DraftMount[],
  checks: readonly ProjectCheck[] = [],
): RequestOf<"projects", "POST"> {
  const name = fields.name.trim();
  if (!name) throw new Error("Enter a project name.");
  if (!fields.dir.trim()) {
    throw new Error(fields.temp ? "Wait for the daemon to resolve the temporary directory." : "Enter a directory.");
  }
  const all = primary && primary.mode !== "rw" ? [primary, ...mounts] : mounts;
  if (all.some((mount) => !mount.to.trim())) throw new Error("Enter a destination for every mount.");
  return {
    ...fields,
    name,
    mounts: all
      .filter((mount) => !(mount.mode === "rw" && isPrimaryMount(fields, mount)))
      .map(({ from, to, mode }) => ({ from, to, mode })),
    checks: checks.map(({ name, command, paths, timeoutS, network }) => ({ name, command, paths, timeoutS, network })),
  };
}
