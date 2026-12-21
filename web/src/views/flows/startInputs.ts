//! The Start dialog's model: one field per declared `FlowInput`, and the inputs object a start
//! sends (`FlowStart.inputs_json`). Pure, so the mapping is tested without a page.
//!
//! Raw values go as the daemon expects them (as `slopctl flow start` sends them): numbers and
//! booleans as JSON scalars; a worktree (ID), agent (name), card (key), text or choice as a
//! string. A field left empty is omitted when the input has a default, so the daemon applies
//! it; an agent input defaulting to `"attached"` is prefilled with the worktree's attached
//! agent instead, which the user sees and may change.

import type { StartInputs } from "../../app/services/runs";
import type { FlowInput, SessionView } from "../../protocol/gen/slopworld_pb";

/** The default that means "the agent attached to the worktree". */
export const ATTACHED = "attached";

export type InputKind = "worktree" | "agent" | "card" | "str" | "int" | "bool" | "choice";

const KINDS: ReadonlySet<string> = new Set(["worktree", "agent", "card", "str", "int", "bool", "choice"]);

/** An unknown kind reads as text, the kind every value can be typed as. */
export function inputKind(input: FlowInput): InputKind {
  return KINDS.has(input.kind) ? (input.kind as InputKind) : "str";
}

/** An input's declared default, parsed; undefined when it has none or it does not parse. */
export function declaredDefault(input: FlowInput): unknown {
  if (input.defaultJson === undefined) return undefined;
  try {
    return JSON.parse(input.defaultJson) as unknown;
  } catch {
    return undefined;
  }
}

export const hasDefault = (input: FlowInput) => input.defaultJson !== undefined;

/** What the dialog holds per input: typed text, or a checkbox's state. */
export type Draft = Readonly<Record<string, string | boolean>>;

/** A field's starting value: the declared default where it is a concrete value, else empty. */
export function initialDraft(inputs: readonly FlowInput[]): Record<string, string | boolean> {
  const draft: Record<string, string | boolean> = {};
  for (const input of inputs) {
    const value = declaredDefault(input);
    const kind = inputKind(input);
    if (kind === "bool") draft[input.name] = value === true;
    else if (kind === "agent" && value === ATTACHED) draft[input.name] = "";
    else if (typeof value === "string" || typeof value === "number") draft[input.name] = String(value);
    else draft[input.name] = "";
  }
  return draft;
}

/**
 * A checkout: the project's name (`SessionView.project`) and the worktree's ID. Worktree IDs are
 * unique only within a project (every project has a `main`), so both name it.
 */
export interface Checkout {
  readonly project: string;
  readonly worktree: string;
}

/** Agents attached to a checkout (sessions in it), configured agents first, by name. */
export function attachedAgents(sessions: readonly SessionView[], checkout: Checkout): SessionView[] {
  if (!checkout.project || !checkout.worktree) return [];
  return sessions
    .filter(
      (session) =>
        !session.host &&
        session.project === checkout.project &&
        session.worktree === checkout.worktree &&
        (session.launch?.agent || session.worker?.enabled),
    )
    .sort((a, b) => Number(!!a.worker?.enabled) - Number(!!b.worker?.enabled) || a.name.localeCompare(b.name));
}

/** The checkout the flow's (first) worktree input names, in the flow's project (by name). */
export function chosenCheckout(inputs: readonly FlowInput[], draft: Draft, project: string): Checkout {
  const input = inputs.find((each) => inputKind(each) === "worktree");
  return { project, worktree: input ? String(draft[input.name] ?? "") : "" };
}

/**
 * Fill agent inputs that default to the attached agent with the first agent attached to the
 * flow's worktree input, in the flow's project (by name), when there is exactly one worktree
 * input. An input the user set (`userSet`) stays; any other follows the worktree, so switching
 * worktrees refills it, or clears it when the new worktree has no attached agent (the daemon then
 * picks the attached one itself).
 */
export function prefillAttached(
  inputs: readonly FlowInput[],
  draft: Draft,
  sessions: readonly SessionView[],
  userSet: ReadonlySet<string>,
  project: string,
): Record<string, string | boolean> {
  const next = { ...draft };
  if (inputs.filter((input) => inputKind(input) === "worktree").length !== 1) return next;
  const attached = attachedAgents(sessions, chosenCheckout(inputs, draft, project))[0];
  for (const input of inputs) {
    if (inputKind(input) !== "agent" || declaredDefault(input) !== ATTACHED || userSet.has(input.name)) continue;
    next[input.name] = attached?.name ?? "";
  }
  return next;
}

const NEEDS: Record<InputKind, string> = {
  worktree: "Pick a worktree.",
  agent: "Pick an agent.",
  card: "Pick a card.",
  str: "Fill this in.",
  int: "Enter a whole number.",
  bool: "",
  choice: "Pick one.",
};

export interface StartMapping {
  readonly inputs: StartInputs;
  /** Field problems by input name; nothing is sent while any remain. */
  readonly problems: Readonly<Record<string, string>>;
}

/**
 * The inputs object for a start, or the problems that stop it. Given `touched` (a dry run on a
 * recorded event, which may carry inputs itself), an empty field is no problem and a bool the user
 * never set is left out, so the event's own value stands; what the user typed is still checked.
 */
export function startInputs(declared: readonly FlowInput[], draft: Draft, touched?: ReadonlySet<string>): StartMapping {
  const inputs: Record<string, string | number | boolean> = {};
  const problems: Record<string, string> = {};
  for (const input of declared) {
    const kind = inputKind(input);
    const raw = draft[input.name];
    if (kind === "bool") {
      if (!touched || touched.has(input.name)) inputs[input.name] = raw === true;
      continue;
    }
    const text = typeof raw === "string" ? raw.trim() : "";
    if (!text) {
      if (!touched && !hasDefault(input)) problems[input.name] = NEEDS[kind];
      continue;
    }
    if (kind === "int") {
      if (!/^-?\d+$/.test(text) || !Number.isSafeInteger(Number(text))) {
        problems[input.name] = `A whole number, not "${text}".`;
        continue;
      }
      inputs[input.name] = Number(text);
      continue;
    }
    if (kind === "choice" && input.choices.length && !input.choices.includes(text)) {
      problems[input.name] = `One of ${input.choices.join(", ")}.`;
      continue;
    }
    inputs[input.name] = text;
  }
  return { inputs, problems };
}
