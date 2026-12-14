import { beforeEach, describe, expect, it, vi } from "vitest";
import type { AlertOptions } from "../src/ui/kit/prompts";

const prompts = vi.hoisted(() => ({ showAlert: vi.fn<(options: AlertOptions) => () => void>() }));
vi.mock("../src/ui/kit/prompts", () => prompts);

import { closeOrAsk, DialogDrafts } from "../src/ui/kit/draftGuard";

describe("closing a window over a draft", () => {
  beforeEach(() => prompts.showAlert.mockReset());

  it("closes at once when nothing is unsaved", () => {
    const close = vi.fn();
    closeOrAsk(false, close);
    expect(close).toHaveBeenCalledOnce();
    expect(prompts.showAlert).not.toHaveBeenCalled();
  });

  it("asks first, keeps the window on Keep editing and closes only on Discard", () => {
    const close = vi.fn();
    closeOrAsk(true, close, "Close the card and discard the unsaved description?");
    expect(close).not.toHaveBeenCalled();
    const asked = prompts.showAlert.mock.calls[0]![0];
    expect(asked).toMatchObject({
      message: "Close the card and discard the unsaved description?",
      primary: "Discard",
      secondary: "Keep editing",
      danger: true,
    });
    asked.onSecondary?.();
    expect(close).not.toHaveBeenCalled();
    asked.onPrimary?.();
    expect(close).toHaveBeenCalledOnce();
  });

  it("follows each registered draft as it is at close time, until it leaves the dialog", () => {
    const drafts = new DialogDrafts();
    expect(drafts.unsaved()).toBe(false);
    let edited = false;
    const remove = drafts.add(() => edited);
    drafts.add(() => false);
    expect(drafts.unsaved()).toBe(false);
    edited = true;
    expect(drafts.unsaved()).toBe(true);
    remove();
    expect(drafts.unsaved()).toBe(false);
  });
});
