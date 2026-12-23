//! One line per journaled call: what it does, did, or failed to do, read from its arguments,
//! its result and its links. The raw JSON stays one click away (`CallRow.tsx`), so a call or a
//! result shape this file does not know falls back to the call's name and arguments.
//!
//! Argument shapes are the flow API's (`slopd/src/flows/api`): a typed value is a reference
//! (`{"$ref": "agent", "id", "name"}`), a worktree or task often its bare ID. Links carry the
//! readable names, so they are asked first.

import type { FlowCallView } from "../../protocol/gen/slopworld_pb";

/** How a line reads: `bad` for a failure or a refusal, `you` for what waits on or came from you. */
type CallTone = "plain" | "bad" | "you";

export interface CallText {
  readonly text: string;
  readonly tone: CallTone;
}

type Json = Record<string, unknown>;
type CallLike = Pick<FlowCallView, "name" | "argsJson" | "state" | "outcomeJson" | "error" | "links">;

const LINE_LIMIT = 160;

function parse(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return undefined;
  }
}

const object = (value: unknown): Json =>
  value && typeof value === "object" && !Array.isArray(value) ? (value as Json) : {};
const string = (value: unknown): string => (typeof value === "string" ? value : "");

/** The first line that says something, cut to fit one row. */
function gist(text: string, limit = LINE_LIMIT): string {
  const line =
    text
      .split("\n")
      .map((each) => each.trim())
      .find(Boolean) ?? "";
  return line.length > limit ? `${line.slice(0, limit - 1)}…` : line;
}

/** A message's text: a heading line such as "Changes requested:" is joined with what follows. */
function message(text: string): string {
  const lines = text
    .split("\n")
    .map((each) => each.trim())
    .filter(Boolean);
  return gist(lines[0]?.endsWith(":") && lines[1] ? `${lines[0]} ${lines[1]}` : (lines[0] ?? ""));
}

const withDetail = (text: string, detail: string) => (detail ? `${text}: ${detail}` : text);
const shortHash = (hash: unknown) => string(hash).slice(0, 7);

/** What a call's line is written from. */
interface Facts {
  readonly name: string;
  readonly args: Json;
  /** The result as an object; empty when there is none or it is a plain value. */
  readonly out: Json;
  /** Finished with a result, so `out` may be read. */
  readonly done: boolean;
  readonly link: (kind: string) => string;
}

/** A reference's or value's readable name: an agent's name, a card's key, else its ID. */
function named(value: unknown): string {
  if (typeof value === "string") return value;
  const ref = object(value);
  return string(ref.name) || string(ref.key) || string(ref.id);
}

const agentOf = (facts: Facts, arg: unknown, fallback = "the agent") => facts.link("agent") || named(arg) || fallback;
const cardsOf = (facts: Facts) => {
  const cards = facts.args.cards;
  const names = (Array.isArray(cards) ? cards : [cards]).map(named).filter(Boolean);
  // A bare card ID means nothing to a reader; its link has the key.
  const linked = facts.link("card");
  return names.length > 1 ? names.join(", ") : linked || names[0] || "the card";
};

const COLUMN_ROLES: Record<string, string> = {
  backlog: "Backlog",
  ready: "Ready",
  in_progress: "In progress",
  review: "Review",
  blocked: "Blocked",
  done: "Done",
};
const column = (value: unknown) => COLUMN_ROLES[string(value)] ?? string(value);
const person = (value: unknown) => (named(value) === "host" ? "you" : named(value));

/** A structured result's fields on one line, `$type` and empty ones left out. */
const fields = (out: Json) =>
  gist(
    Object.entries(out)
      .filter(([key, value]) => key !== "$type" && value !== "" && value !== null && typeof value !== "object")
      .map(([, value]) => String(value))
      .join(" · "),
  );

const line = (text: string, tone: CallTone = "plain"): CallText => ({ text, tone });

function taskEnd(facts: Facts, who: string, what: string): CallText {
  const { out } = facts;
  const status = string(out.status);
  if (out.ok === false && out.error) return line(withDetail(`${who} did not finish`, gist(string(out.error))), "bad");
  if (out.ok === true || status === "done") return line(withDetail(`${who} finished`, what));
  if (status === "failed" || status === "canceled") return line(withDetail(`${who} did not finish`, status), "bad");
  return line(withDetail(`Sent to ${who}`, what));
}

function answered(facts: Facts): CallText {
  const { args, out } = facts;
  const key = string(out.choice);
  const choices = Array.isArray(args.choices) ? args.choices.map(object) : [];
  const label = string(choices.find((each) => each.key === key)?.label) || key;
  const by = string(out.by) === "deadline" ? "The deadline chose" : "You chose";
  return line(withDetail(label ? `${by} ${label}` : "You answered", gist(string(out.comment))), "you");
}

function command(args: Json): string {
  const rest = Array.isArray(args.args) ? args.args.map(String) : [];
  return gist([string(args.command), ...rest].join(" "), 80);
}

/** Each known call's line; the state decides whether it reads as under way or as done. */
const LINES: Record<string, (facts: Facts) => CallText> = {
  "worktree.rebase": ({ args, out, done }) => {
    const onto = string(args.onto) || "main";
    if (!done) return line(`Rebase onto ${onto}`);
    if (out.ok === false) return line(withDetail(`Rebase onto ${onto} conflicts`, gist(string(out.error))), "bad");
    return line(out.moved === false ? `Already up to date with ${onto}` : `Rebased onto ${onto}`);
  },
  "worktree.land": ({ out, done }) => {
    if (!done) return line("Land the branch");
    if (out.ok === false) return line(withDetail("Land refused", gist(string(out.error))), "bad");
    return line(out.head ? `Landed as ${shortHash(out.head)}` : "Landed");
  },
  "worktree.create": ({ args, link, done }) =>
    line(`${done ? "Created" : "Create"} worktree ${string(args.name) || link("worktree")}`.trim()),
  "worktree.remove": ({ out, done, link }) => {
    if (out.ok === false) return line(withDetail("Worktree kept", gist(string(out.error))), "bad");
    return line(`${done ? "Removed" : "Remove"} worktree ${link("worktree")}`.trim());
  },
  "checks.run": ({ out, done }) => {
    if (!done) return line("Run the project's checks");
    if (out.passed === false) return line(withDetail("Checks failed", gist(string(out.summary))), "bad");
    return line(out.head ? `Checks passed on ${shortHash(out.head)}` : "Checks passed");
  },
  "worker.spawn": (facts) => {
    const who = named(object(facts.out).agent) || facts.link("agent");
    const template = string(facts.args.template);
    if (!facts.done) return line(template ? `Start a worker from ${template}` : "Start a worker");
    return line(`Started ${who || "a worker"}${template ? ` from ${template}` : ""}`);
  },
  "worker.result": (facts) => {
    const who = agentOf(facts, object(facts.args.worker).agent, "the worker");
    return line(facts.done ? withDetail(`${who} reported`, fields(facts.out)) : `Result from ${who}`);
  },
  "task.send": (facts) => {
    const who = agentOf(facts, facts.args.to);
    const what = message(string(facts.args.text));
    return facts.done ? taskEnd(facts, who, what) : line(withDetail(`Task for ${who}`, what));
  },
  "task.followup": (facts) => {
    const what = message(string(facts.args.text));
    const who = agentOf(facts, null);
    return facts.done ? taskEnd(facts, who, what) : line(withDetail(`Follow-up for ${who}`, what));
  },
  "task.wait": (facts) => {
    const task = facts.link("task") || named(facts.args.task);
    return facts.done ? taskEnd(facts, `Task ${task}`, "") : line(`Task ${task} to finish`);
  },
  "task.cancel": ({ args, link }) => line(`Cancel task ${link("task") || named(args.task)}`),
  "ask.host": (facts) =>
    facts.done ? answered(facts) : line(withDetail("Your answer", gist(string(facts.args.title))), "you"),
  "notify.host": ({ args, done }) => line(withDetail(done ? "Notified you" : "Notify you", message(string(args.text)))),
  "host.run": ({ args, out, done }) => {
    const what = command(args);
    if (!done) return line(`Run ${what}`);
    if (out.ok !== false) return line(`Ran ${what}`);
    return line(
      withDetail(`${what} failed (exit ${String(out.code)})`, gist(string(out.stderr) || string(out.stdout))),
      "bad",
    );
  },
  "card.update": (facts) => {
    const { args, done } = facts;
    const changes = [
      args.column ? `to ${column(args.column)}` : "",
      args.assignee ? `assigned to ${person(args.assignee)}` : "",
      args.comment ? "with a comment" : "",
    ].filter(Boolean);
    const verb = args.column ? (done ? "Moved" : "Move") : done ? "Updated" : "Update";
    return line([`${verb} ${cardsOf(facts)}`, changes.join(", ")].filter(Boolean).join(" "));
  },
  "card.create": ({ args, done, link }) =>
    line(withDetail(`${done ? "Created" : "Create"} card ${link("card")}`.trim(), gist(string(args.title)))),
  "card.comment": (facts) =>
    line(withDetail(`${facts.done ? "Commented" : "Comment"} on ${cardsOf(facts)}`, message(string(facts.args.text)))),
  "card.wait_column": (facts) =>
    line(`${facts.done ? "Card reached" : "Card to reach"} ${column(facts.args.column) || "its column"}`),
  "flows.start": ({ args, done, link }) =>
    line(`${done ? "Started" : "Start"} flow ${string(args.name) || link("run")}`.trim()),
  "agent.prompt": (facts) =>
    line(
      withDetail(
        `${facts.done ? "Prompted" : "Prompt"} ${agentOf(facts, facts.args.agent)}`,
        message(string(facts.args.text)),
      ),
    ),
  "agent.stop": (facts) => line(`${facts.done ? "Stopped" : "Stop"} ${agentOf(facts, facts.args.agent)}`),
  prompt: ({ args }) => line(`Library prompt ${string(args.name)}`.trim()),
  sleep: ({ args, done }) => line(`${done ? "Slept" : "Sleep"} ${string(args.duration)}`.trim()),
};

/** An unknown call: its name with its arguments as they are. */
function raw({ name, args }: Facts): CallText {
  const flat = JSON.stringify(args);
  return line(flat === "{}" ? name : `${name} ${gist(flat, 80)}`);
}

/** A call on one line. A failed call says so, with the error's first line. */
export function callText(call: CallLike): CallText {
  const facts: Facts = {
    name: call.name,
    args: object(parse(call.argsJson)),
    out: call.error ? {} : object(parse(call.outcomeJson)),
    // A planned call of a dry run reads as something it would do, whatever placeholder it got.
    done: call.state === "finished" && !call.error,
    link: (kind) => {
      const found = call.links.find((each) => each.kind === kind);
      return found ? found.label || found.id : "";
    },
  };
  const described = (LINES[call.name] ?? raw)(facts);
  if (call.error) return line(withDetail(`${described.text} failed`, gist(call.outcomeJson)), "bad");
  return described;
}
