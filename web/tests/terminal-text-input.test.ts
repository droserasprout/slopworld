import { describe, expect, it } from "vitest";
import { TerminalTextInput } from "../src/views/terminal/textInput";

function setup() {
  const field = { value: "" };
  const sent: string[] = [];
  const pending = new Map<number, () => void>();
  let next = 0;
  const input = new TerminalTextInput(
    () => field,
    (text) => sent.push(text),
    {
      setTimeout: (run) => {
        pending.set(++next, run);
        return next;
      },
      clearTimeout: (timer) => void pending.delete(timer as number),
    },
  );
  const fire = () => {
    const due = [...pending.values()];
    pending.clear();
    for (const run of due) run();
  };
  return { field, sent, pending, fire, input };
}

const key = (keyCode = 65, isComposing = false) => ({ keyCode, isComposing });

describe("terminal text input", () => {
  it("sends typed text as it lands and empties the field", () => {
    const { field, sent, input } = setup();
    field.value = "ls";
    input.input({ isComposing: false });
    expect(sent).toEqual(["ls"]);
    expect(field.value).toBe("");
    input.flush();
    expect(sent).toEqual(["ls"]);
  });

  it("holds a composition until it commits, then sends the commit once", () => {
    const { field, sent, pending, fire, input } = setup();
    input.compositionStart();
    field.value = "ni";
    input.input({ isComposing: true });
    input.settle();
    expect(input.ownsKey(key())).toBe(true);
    expect(sent).toEqual([]);
    input.compositionEnd("你");
    expect(input.composing).toBe(false);
    // The final input event drains the commit, not the field's own text.
    field.value = "你";
    input.input({ isComposing: false });
    expect(sent).toEqual(["你"]);
    fire();
    expect(sent).toEqual(["你"]);
    expect(pending.size).toBe(0);
  });

  it("sends a commit with no input event after it from the fallback timer", () => {
    const { sent, fire, input } = setup();
    input.compositionStart();
    input.compositionEnd("é");
    expect(sent).toEqual([]);
    fire();
    expect(sent).toEqual(["é"]);
  });

  it("sends a waiting commit before the next key or composition", () => {
    const { sent, input } = setup();
    input.compositionStart();
    input.compositionEnd("a");
    expect(input.ownsKey(key())).toBe(false);
    input.sendCommit();
    expect(sent).toEqual(["a"]);
    input.compositionStart();
    input.compositionEnd("b");
    input.compositionStart();
    expect(sent).toEqual(["a", "b"]);
    expect(input.ownsKey(key(229))).toBe(true);
  });

  it("drops an open composition on blur but sends typed text", () => {
    const { field, sent, input } = setup();
    input.compositionStart();
    field.value = "draft";
    input.blur();
    expect([sent, field.value, input.composing]).toEqual([[], "", false]);
    field.value = "typed";
    input.blur();
    expect(sent).toEqual(["typed"]);
  });

  it("forgets a pending commit on reset", () => {
    const { field, sent, pending, fire, input } = setup();
    input.compositionStart();
    input.compositionEnd("lost");
    field.value = "lost";
    input.reset();
    expect([field.value, pending.size]).toEqual(["", 0]);
    fire();
    input.flush();
    expect(sent).toEqual([]);
  });
});
