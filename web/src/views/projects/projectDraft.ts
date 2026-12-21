//! Project mount identity, check rows, gates and request mapping for the editor.

import type { Mount, Project, ProjectCheck, ProjectFinishGate, ProjectLand } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";

export type DraftMount = Pick<Mount, "from" | "to" | "mode">;

/** One check as the editor holds it: paths and the time limit as typed. */
export type DraftCheck = { name: string; command: string; paths: string; timeout: string; network: boolean };
/** The land and finish gates, and flow approval, as the editor holds them. */
export type DraftGates = {
  requireChecks: boolean;
  requireSigned: boolean;
  finishGate: boolean;
  retries: string;
  /** Agent-written flows need the user's approval before they can be turned on. */
  flowApproval: boolean;
};

const CHECK_TIMEOUT_S = 1800;
const MAX_CHECK_TIMEOUT_S = 86_400;
const FINISH_RETRIES = 2;
const MAX_FINISH_RETRIES = 10;

export function draftChecks(project: Pick<Project, "checks"> | undefined): DraftCheck[] {
  return (project?.checks ?? []).map((check) => ({
    name: check.name ?? "",
    command: check.command ?? "",
    paths: check.paths.join(" "),
    timeout: String(check.timeoutS ?? CHECK_TIMEOUT_S),
    network: check.network ?? false,
  }));
}

/** The daemon's defaults fill what a project leaves unset. */
export function draftGates(project: Pick<Project, "land" | "finishGate" | "flowApproval"> | undefined): DraftGates {
  return {
    requireChecks: project?.land?.requireChecks ?? true,
    requireSigned: project?.land?.requireSigned ?? false,
    finishGate: project?.finishGate?.enabled ?? false,
    retries: String(project?.finishGate?.retries ?? FINISH_RETRIES),
    flowApproval: project?.flowApproval ?? true,
  };
}

function whole(text: string, min: number, max: number, what: string): number {
  const value = Number(text.trim());
  if (!/^\d+$/u.test(text.trim()) || value < min || value > max) {
    throw new Error(`${what} must be a whole number from ${min} to ${max}.`);
  }
  return value;
}

/** The checks and gates of a save, checked as the daemon will check them. */
export function gatesRequest(
  checks: readonly DraftCheck[],
  gates: DraftGates,
): { checks: ProjectCheckInit[]; land: ProjectLandInit; finishGate: ProjectFinishGateInit; flowApproval: boolean } {
  const names = new Set<string>();
  const rows = checks.map((check) => {
    const name = check.name.trim();
    if (!/^[A-Za-z0-9._-]+$/u.test(name)) {
      throw new Error(`Name every check with letters, digits, '-', '_' or '.'${name ? `: ${name}` : ""}.`);
    }
    if (names.has(name)) throw new Error(`Two checks are named ${name}.`);
    names.add(name);
    if (!check.command.trim()) throw new Error(`Check ${name} has no command.`);
    return {
      name,
      command: check.command.trim(),
      paths: check.paths.split(/[\s,]+/u).filter(Boolean),
      timeoutS: BigInt(whole(check.timeout, 1, MAX_CHECK_TIMEOUT_S, `The time limit of check ${name}`)),
      network: check.network,
    };
  });
  return {
    checks: rows,
    land: { requireChecks: gates.requireChecks, requireSigned: gates.requireSigned },
    finishGate: {
      enabled: gates.finishGate,
      retries: whole(gates.retries, 0, MAX_FINISH_RETRIES, "Finish gate retries"),
    },
    flowApproval: gates.flowApproval,
  };
}

type ProjectCheckInit = Pick<ProjectCheck, "name" | "command" | "paths" | "timeoutS" | "network">;
type ProjectLandInit = Pick<ProjectLand, "requireChecks" | "requireSigned">;
type ProjectFinishGateInit = Pick<ProjectFinishGate, "enabled" | "retries">;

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
 * The whole project for a save, which replaces it. `saved` carries the checks, land policy
 * and finish gate, the editor's or the saved ones, so no save drops them.
 */
export function projectRequest(
  fields: { name: string; dir: string; temp: boolean; worktreeRoot: string },
  primary: DraftMount | undefined,
  mounts: readonly DraftMount[],
  saved: {
    checks?: readonly ProjectCheckInit[];
    land?: ProjectLandInit;
    finishGate?: ProjectFinishGateInit;
    flowApproval?: boolean;
  } = {},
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
    checks: (saved.checks ?? []).map(({ name, command, paths, timeoutS, network }) => ({
      name,
      command,
      paths,
      timeoutS,
      network,
    })),
    ...(saved.land && { land: { requireChecks: saved.land.requireChecks, requireSigned: saved.land.requireSigned } }),
    ...(saved.finishGate && {
      finishGate: { enabled: saved.finishGate.enabled, retries: saved.finishGate.retries },
    }),
    ...(saved.flowApproval !== undefined && { flowApproval: saved.flowApproval }),
  };
}
