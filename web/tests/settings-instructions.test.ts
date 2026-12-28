import { create } from "@bufbuild/protobuf";
import { expect, it } from "vitest";
import { ConfigSchema, InstructionsSchema } from "../src/protocol/gen/slopworld_pb";
import { configFields, configPatch } from "../src/views/settings/ConfigPage";
import { Draft } from "../src/views/settings/draft";
import { instructionFields, storedInstructions } from "../src/views/settings/pages/instructions";

const builtin = create(InstructionsSchema, {
  worktrees: { enabled: true, text: "Use a worktree." },
  delegation: { enabled: true, text: "Spawn workers." },
  board: { enabled: true, text: "Read the card." },
  finishing: { enabled: true, text: "Run the checks." },
  asking: { enabled: true, text: "Ask first." },
});
const fields = instructionFields(builtin);
const config = create(ConfigSchema, {
  daemon: {
    instructions: {
      worktrees: { enabled: true, text: "" },
      delegation: { enabled: false, text: "Do it alone." },
      board: { enabled: true, text: "" },
      finishing: { enabled: true, text: "" },
      asking: { enabled: true, text: "" },
    },
  },
});
const board = "daemon.instructions.board.text";
const delegation = "daemon.instructions.delegation.text";

it("shows the built-in text where none is stored", () => {
  expect(configFields(config, fields)).toMatchObject({
    "daemon.instructions.worktrees.text": "Use a worktree.",
    "daemon.instructions.delegation.enabled": "false",
    [delegation]: "Do it alone.",
    [board]: "Read the card.",
  });
});

it("stores a blank or built-in text as empty and any other as typed", () => {
  const changes = {
    [board]: " Read the card.\n",
    [delegation]: " \n",
    "daemon.instructions.asking.text": "Ask me.\n",
    "daemon.instructions.asking.enabled": "false",
  };
  const stored = storedInstructions(changes, builtin);
  expect(stored).toEqual({
    [board]: "",
    [delegation]: "",
    "daemon.instructions.asking.text": "Ask me.\n",
    "daemon.instructions.asking.enabled": "false",
  });
  const patch = configPatch(stored, fields);
  expect(patch.paths).toEqual(Object.keys(changes));
  expect(patch.values.daemon?.instructions?.asking).toMatchObject({ enabled: false, text: "Ask me.\n" });
  expect(patch.values.daemon?.instructions?.board?.text).toBe("");
});

it("resets to the built-in text, which then saves as empty and leaves no edit", () => {
  const field = fields.find(({ path }) => path === delegation)!;
  const draft = new Draft();
  draft.load(configFields(config, fields));
  draft.edit(delegation, field.factoryValue!()!);
  const submitted = draft.changes();
  expect(storedInstructions(submitted, builtin)).toEqual({ [delegation]: "" });
  draft.acknowledge(submitted);
  config.daemon!.instructions!.delegation!.text = "";
  draft.load(configFields(config, fields));
  expect(draft.values.get()[delegation]).toBe("Spawn workers.");
  expect(draft.changes()).toEqual({});
  expect(draft.conflicts.get()).toEqual([]);
});

it("refuses texts the daemon would refuse", () => {
  const field = fields.find(({ path }) => path === board)!;
  expect(field.validate!("é".repeat(1200))).toBeUndefined();
  expect(field.validate!("🦀".repeat(1200))).toBeUndefined();
  expect(field.validate!("a".repeat(1201))).toBe("1201 characters; at most 1200 are allowed.");
  expect(field.validate!("One.\n\tTwo.")).toBeUndefined();
  const finishing = fields.find(({ path }) => path === "daemon.instructions.finishing.text")!;
  expect(finishing.validate!("a".repeat(500))).toBeUndefined();
  expect(finishing.validate!("a".repeat(501))).toBe("501 characters; at most 500 are allowed.");
  expect(field.validate!("a\u0000")).toContain("control characters");
});
