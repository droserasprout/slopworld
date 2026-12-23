import { create } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import { FlowCallViewSchema } from "../src/protocol/gen/slopworld_pb";
import { callText } from "../src/views/flows/callText";

function text(
  name: string,
  args: unknown,
  outcome?: unknown,
  extra: { state?: string; error?: boolean; links?: { kind: string; id: string; label?: string }[] } = {},
) {
  return callText(
    create(FlowCallViewSchema, {
      name,
      argsJson: JSON.stringify(args),
      state: extra.state ?? (outcome === undefined ? "started" : "finished"),
      outcomeJson: outcome === undefined ? "" : extra.error ? String(outcome) : JSON.stringify(outcome),
      error: extra.error,
      links: extra.links,
    }),
  );
}

const lead = { kind: "agent", id: "a1", label: "lead" };

describe("call lines", () => {
  it("say what a rebase, the checks and a land came to", () => {
    const rebase = { worktree: "w1", onto: "main" };
    expect(text("worktree.rebase", rebase).text).toBe("Rebase onto main");
    expect(text("worktree.rebase", rebase, { ok: true, moved: true }).text).toBe("Rebased onto main");
    expect(text("worktree.rebase", rebase, { ok: true, moved: false }).text).toBe("Already up to date with main");
    expect(text("worktree.rebase", rebase, { ok: false, error: "conflict in a.ts\nmore" })).toEqual({
      text: "Rebase onto main conflicts: conflict in a.ts",
      tone: "bad",
    });
    expect(text("checks.run", {}, { passed: true, head: "c27f5d3aa" }).text).toBe("Checks passed on c27f5d3");
    expect(text("checks.run", {}, { passed: false, summary: "\nlint: 2 errors" })).toEqual({
      text: "Checks failed: lint: 2 errors",
      tone: "bad",
    });
    expect(text("worktree.land", {}, { ok: false, error: "in use" })).toMatchObject({ tone: "bad" });
  });

  it("name the agent and how its task ended", () => {
    const args = { to: { $ref: "agent", id: "a1", name: "old-name" }, text: "Changes requested:\nCover it." };
    const links = [lead];
    expect(text("task.send", args, undefined, { links }).text).toBe("Task for lead: Changes requested: Cover it.");
    expect(text("task.send", args, { status: "done" }, { links }).text).toBe(
      "lead finished: Changes requested: Cover it.",
    );
    expect(text("task.send", args, { status: "queued", ok: false, error: "" }, { links }).text).toMatch(
      /^Sent to lead/,
    );
    expect(text("task.send", args, { status: "failed", ok: false, error: "checks failed after 3 attempts" })).toEqual({
      text: "old-name did not finish: checks failed after 3 attempts",
      tone: "bad",
    });
    expect(text("worker.result", { task: "t1" }, { verdict: "approve", notes: "Fine." }, { links }).text).toBe(
      "lead reported: approve · Fine.",
    );
  });

  it("quote your answer by its label, and say when a deadline gave it", () => {
    const args = { title: "Deliver x", choices: [{ key: "changes", label: "Request changes" }] };
    expect(text("ask.host", args)).toEqual({ text: "Your answer: Deliver x", tone: "you" });
    expect(text("ask.host", args, { choice: "changes", comment: "Cover it.", by: "host" }).text).toBe(
      "You chose Request changes: Cover it.",
    );
    expect(text("ask.host", args, { choice: "changes", by: "deadline" }).text).toBe(
      "The deadline chose Request changes",
    );
    // An open question has no choice.
    expect(text("ask.host", { choices: [] }, { choice: "", comment: "Use 9.9.9.9" }).text).toBe(
      "You answered: Use 9.9.9.9",
    );
  });

  it("read board edits and commands", () => {
    const card = { $ref: "card", id: "c1", key: "SW-1" };
    expect(text("card.update", { cards: [card], column: "review", assignee: "host" }, null).text).toBe(
      "Moved SW-1 to Review, assigned to you",
    );
    expect(text("card.update", { cards: [card, { ...card, key: "SW-2" }], comment: "x" }, null).text).toBe(
      "Updated SW-1, SW-2 with a comment",
    );
    expect(text("host.run", { command: "vm-live", args: ["status"] }, { ok: true, code: 0 }).text).toBe(
      "Ran vm-live status",
    );
    expect(text("host.run", { command: "vm-live", args: [] }, { ok: false, code: 2, stderr: "no VM" })).toEqual({
      text: "vm-live failed (exit 2): no VM",
      tone: "bad",
    });
  });

  it("fall back to the call's name for what they do not know", () => {
    expect(text("wait_any", { tasks: ["t1"] }).text).toBe('wait_any {"tasks":["t1"]}');
    expect(text("card.get", {}, null).text).toBe("card.get");
    expect(callText(create(FlowCallViewSchema, { name: "worktree.land", argsJson: "not json" })).text).toBe(
      "Land the branch",
    );
    // An error is text, not a result; a planned call has only a placeholder for one.
    expect(text("worktree.land", {}, "wall time passed", { error: true })).toEqual({
      text: "Land the branch failed: wall time passed",
      tone: "bad",
    });
    expect(text("worktree.rebase", { onto: "main" }, { ok: true, moved: false }, { state: "planned" }).text).toBe(
      "Rebase onto main",
    );
  });
});
