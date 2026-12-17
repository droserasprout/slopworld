import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { describe, expect, it } from "vitest";
import {
  BoardLinkSchema,
  GitCallSchema,
  LandBlockerSchema,
  LandCommitSchema,
  LandReplySchema,
  LandStepSchema,
  ProjectBoardSchema,
} from "../src/protocol/gen/slopworld_pb";
import { landableWorktree } from "../src/views/board/boardModel";
import { blockerViews, canLand, NO_OVERRIDES, outcome, rangeLabel, stepViews } from "../src/views/projects/landModel";

const commits = [create(LandCommitSchema, { sha: "bbbbbbb222", subject: "Add it", signed: true })];

function reply(fields: MessageInitShape<typeof LandReplySchema> = {}) {
  return create(LandReplySchema, { target: "main", from: "aaaaaaa111", to: "bbbbbbb222", commits, ...fields });
}

const planned = reply({
  steps: [
    create(LandStepSchema, { name: "check", state: "ok", detail: "1 commit to land on main" }),
    create(LandStepSchema, { name: "fast_forward", state: "planned" }),
  ],
});

const blocked = reply({
  blockers: [
    create(LandBlockerSchema, { code: "checklist_open", message: "SW-1 has 1 unchecked item", overridable: true }),
    create(LandBlockerSchema, { code: "attached", message: "Sessions use the worktree: worker", overridable: true }),
    create(LandBlockerSchema, { code: "target_dirty", message: "README.md", overridable: false }),
  ],
  steps: [create(LandStepSchema, { name: "check", state: "refused", detail: "3 blockers" })],
});

describe("land dialog", () => {
  it("lets a clean dry run land and names the range", () => {
    expect(canLand(planned, NO_OVERRIDES)).toBe(true);
    expect(canLand(undefined, NO_OVERRIDES)).toBe(false);
    expect(rangeLabel(planned)).toBe("main ← bbbbbbb  (aaaaaaa..bbbbbbb)");
  });

  it("lists every blocker with its fix and offers toggles only for overridable ones", () => {
    const views = blockerViews(blocked);
    expect(views.map((view) => view.code)).toEqual(["checklist_open", "attached", "target_dirty"]);
    expect(views[0]?.override?.key).toBe("forceChecklist");
    expect(views[1]?.override?.key).toBe("stopSessions");
    expect(views[2]?.override).toBeUndefined();
    expect(views[2]?.fix).toContain("never stashes");
    expect(canLand(blocked, NO_OVERRIDES)).toBe(false);
  });

  it("lands only once a dry run with the toggles set refuses nothing", () => {
    const overridable = reply({ blockers: blocked.blockers.slice(0, 2), steps: blocked.steps });
    const toggles = { forceChecklist: true, forceReview: false, stopSessions: true };
    // The rerun with the toggles has not answered yet: its old check still refused.
    expect(canLand(overridable, toggles)).toBe(false);
    const rerun = reply({ blockers: overridable.blockers, steps: planned.steps });
    expect(canLand(rerun, toggles)).toBe(true);
    expect(canLand(rerun, { ...toggles, stopSessions: false })).toBe(false);
    // A blocker the daemon marks fixed-only never lets Land run.
    expect(canLand(reply({ blockers: blocked.blockers, steps: planned.steps }), toggles)).toBe(false);
  });

  it("shows the Git commands of failed steps and says how to finish", () => {
    const failed = reply({
      landed: true,
      steps: [
        create(LandStepSchema, { name: "fast_forward", state: "ok", detail: "main: aaaaaaa..bbbbbbb (1 commit)" }),
        create(LandStepSchema, {
          name: "sweep",
          state: "failed",
          detail: "git clean failed",
          calls: [create(GitCallSchema, { cwd: "/w", argv: ["git", "clean", "-fdX"], exit: 1, stderrTail: "denied" })],
        }),
      ],
    });
    const steps = stepViews(failed.steps);
    expect(steps[0]?.calls).toEqual([]);
    expect(steps[1]?.name).toBe("Sweep ignored files");
    expect(steps[1]?.calls).toEqual(["$ git clean -fdX  (in /w, exit 1)\ndenied"]);
    expect(outcome(failed)).toBe("Landed on main, but Sweep ignored files failed. Land again to finish.");
    expect(outcome(reply({ landed: true }))).toBe("Landed on main.");
    expect(outcome(reply({ steps: [create(LandStepSchema, { name: "fast_forward", state: "failed" })] }))).toBe(
      "Not landed: Fast-forward failed.",
    );
  });

  it("offers Land on a card only for a known worktree link other than main", () => {
    const board = create(ProjectBoardSchema, { id: "b" });
    const context = {
      boards: [board],
      board,
      tasks: [],
      worktrees: [
        { id: "main", project: "repo", label: "repo" },
        { id: "w1", project: "repo", label: "repo / feature" },
      ],
    };
    const link = (target: string, kind = "worktree") => create(BoardLinkSchema, { kind, target });
    expect(landableWorktree(link("w1"), context)?.label).toBe("repo / feature");
    expect(landableWorktree(link("main"), context)).toBeUndefined();
    expect(landableWorktree(link("gone"), context)).toBeUndefined();
    expect(landableWorktree(link("w1", "branch"), context)).toBeUndefined();
  });
});
