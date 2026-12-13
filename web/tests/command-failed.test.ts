import { create, toBinary } from "@bufbuild/protobuf";
import { describe, expect, it, vi } from "vitest";
import { EventSchema } from "../src/protocol/gen/slopworld_pb";
import { commandFailure } from "../src/views/terminal/keyboard";
import { fakeApp } from "./fake-app";

describe("command failures", () => {
  it("reach the listeners of the socket that sent the command", async () => {
    const fake = fakeApp();
    await fake.connect();
    const failed = vi.fn();
    fake.hub.on("commandFailed", failed);
    const value = { session: "agent", action: "image", message: "image exceeds 20 MiB" };
    fake.transport.handlers!.message(
      toBinary(EventSchema, create(EventSchema, { payload: { case: "commandFailed", value } })),
    );
    expect(failed).toHaveBeenCalledWith(expect.objectContaining(value));
  });

  it("name the command and keep the daemon's reason", () => {
    expect(commandFailure({ action: "image", message: "restart this agent to enable image imports" })).toBe(
      "Image paste failed: restart this agent to enable image imports",
    );
    expect(commandFailure({ action: "prompt", message: "no such prompt: review" })).toBe(
      "Prompt insert failed: no such prompt: review",
    );
    expect(commandFailure({ action: "other", message: "x" })).toBe("Command failed: x");
  });
});
