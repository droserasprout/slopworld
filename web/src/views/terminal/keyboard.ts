//! Keyboard and paste input for one terminal pane: key mapping, the stopped-pane and
//! auto-resume guards, and ordered delivery through the paste queue. A paste read before
//! the input lost focus, the pane hid, or the feed changed run or socket is dropped.

import type { AppContext } from "../../app/context";
import { keystrokeCount, type TerminalFeed } from "../../hub/terminal";
import {
  acceptsImagePaste,
  type ClipboardHost,
  type ClipboardSelection,
  choosePasteImage,
  PasteQueue,
  PasteRefused,
  readClipboard,
  readClipboardImage,
} from "../../platform/clipboard";
import type { CommandFailed, SessionView } from "../../protocol/gen/slopworld_pb";
import { mapKey } from "../../terminal/keys";
import { runSessionKey } from "../agents/sessionActions";
import type { TerminalPointer } from "./pointer";
import type { TerminalTextInput } from "./textInput";

type Paste = string | Uint8Array;

interface Pane {
  readonly app: AppContext;
  readonly platform: ClipboardHost;
  readonly textInput: TerminalTextInput;
  paneId(): string;
  feed(): TerminalFeed | null;
  session(): SessionView | undefined;
  /** The pane's session when it is not running: keys run its session actions instead. */
  stopped(): SessionView | undefined;
  autoResumePending(): boolean;
  pointer(): TerminalPointer;
  restartBlink(): void;
  stopScroll(): void;
  feedback(message: string): void;
  /** Keystrokes that never reached the pane. */
  dropped(count: number): void;
}

const FAILED_COMMANDS: Partial<Record<string, string>> = {
  image: "Image paste failed",
  paste: "Paste failed",
  prompt: "Prompt insert failed",
};

/** The pane's notice for a paste or prompt insert the daemon refused. */
export function commandFailure({ action, message }: Pick<CommandFailed, "action" | "message">): string {
  return `${FAILED_COMMANDS[action] ?? "Command failed"}: ${message}`;
}

export class TerminalKeyboard {
  readonly #pane: Pane;
  readonly #queue = new PasteQueue();
  /** Bumped when the input loses focus or the pane hides; a paste read before that is dropped. */
  #focusRevision = 0;

  constructor(pane: Pane) {
    this.#pane = pane;
  }

  sendKeys(keys: string[], literal = false) {
    const pane = this.#pane;
    pane.pointer().clear();
    pane.restartBlink();
    const target = pane.feed();
    if (!target) return;
    const generation = pane.app.hub.generation;
    const run = target.runId;
    const drop = () => pane.dropped(keystrokeCount(keys, literal));
    this.#queue.perform(
      () => {
        if (pane.feed() !== target || run !== target.runId) return;
        if (generation !== pane.app.hub.generation || !target.keys(keys, literal)) drop();
      },
      // Keys queued behind a discarded paste never reached the pane.
      drop,
    );
  }

  /** Paste the system clipboard or PRIMARY selection. */
  pasteFrom(selection: ClipboardSelection) {
    this.#deliver(this.#readSystem(selection));
  }

  keyDown(event: KeyboardEvent) {
    const pane = this.#pane;
    const down = pane.stopped();
    if (down) {
      if (!event.ctrlKey && !event.altKey && !event.metaKey && runSessionKey(pane.app, down, event.key))
        event.preventDefault();
      return;
    }
    // Keep input out of the resume picker while the daemon resumes the agent.
    // Workspace chords were already taken in the capture phase.
    if (pane.autoResumePending()) {
      if (event.key !== "Shift" && event.key !== "Control" && event.key !== "Alt" && event.key !== "Meta")
        event.preventDefault();
      return;
    }
    const feed = pane.feed();
    if (!feed || pane.textInput.ownsKey(event) || event.getModifierState("AltGraph")) return;
    pane.textInput.sendCommit();
    const ctrl = event.ctrlKey && !event.altKey && !event.metaKey;
    if (ctrl && event.code === "KeyC") {
      if (pane.pointer().copy() || event.shiftKey) {
        event.preventDefault();
        return;
      }
    }
    if (ctrl && event.code === "KeyV") {
      // Native browser paste events preserve user gesture permission and image data.
      if (pane.platform === "tauri" || event.repeat) {
        event.preventDefault();
        if (!event.repeat) this.pasteFrom("clipboard");
      }
      return;
    }
    const live = feed.live.get();
    if (
      !live?.altScreen &&
      event.shiftKey &&
      !event.ctrlKey &&
      !event.altKey &&
      !event.metaKey &&
      (event.key === "PageUp" || event.key === "PageDown")
    ) {
      event.preventDefault();
      pane.stopScroll();
      // A page jump is not a gesture: no easing.
      feed.scrollTo(Math.round(feed.position) + Math.max(1, live?.rows ?? 1) * (event.key === "PageUp" ? 1 : -1));
      return;
    }
    const key = mapKey(event, live?.altScreen ?? false);
    if (key === null) return;
    event.preventDefault();
    this.sendKeys([key]);
  }

  input(event: InputEvent) {
    if (this.#pane.autoResumePending()) this.#pane.textInput.discard();
    else this.#pane.textInput.input(event);
  }

  paste(event: ClipboardEvent) {
    const pane = this.#pane;
    event.preventDefault();
    if (pane.autoResumePending()) return;
    const data = event.clipboardData;
    const text = data?.getData("text/plain") ?? "";
    if (text) {
      this.#deliver(Promise.resolve(text));
      return;
    }
    const image = choosePasteImage([...(data?.files ?? [])]);
    if (!image) return;
    if (!acceptsImagePaste(pane.session())) {
      pane.feedback("Images paste only into Claude Code or Codex");
      return;
    }
    if (image instanceof PasteRefused) {
      pane.feedback(image.message);
      return;
    }
    this.#deliver(image.arrayBuffer().then((bytes) => new Uint8Array(bytes)));
  }

  /** The pane hid: pastes still being read are dropped. */
  hidden() {
    this.#focusRevision++;
  }

  /** The input lost focus: pending pastes and the keys queued behind them are dropped. */
  blur() {
    this.#focusRevision++;
    this.#queue.reset();
  }

  /** The feed reset or closed. */
  reset() {
    this.#queue.reset();
  }

  async #readSystem(selection: ClipboardSelection): Promise<Paste> {
    const { platform } = this.#pane;
    const allowImage = selection === "clipboard" && acceptsImagePaste(this.#pane.session());
    const text = await readClipboard(platform, selection);
    if (text || !allowImage) return text;
    return (await readClipboardImage(platform)) ?? "";
  }

  #deliver(value: Promise<Paste>) {
    const pane = this.#pane;
    pane.textInput.settle();
    const target = pane.feed();
    if (!target) return;
    const { hub, workspace } = pane.app;
    const generation = hub.generation;
    const revision = target.reset.get();
    const focus = this.#focusRevision;
    const run = target.runId;
    const current = () =>
      pane.feed() === target &&
      target.reset.get() === revision &&
      target.runId === run &&
      generation === hub.generation &&
      hub.connected &&
      focus === this.#focusRevision &&
      workspace.focused.get() === pane.paneId();
    this.#queue.submit(
      value,
      current,
      async (paste) => {
        pane.feedback("");
        if (!paste.length) return;
        pane.pointer().clear();
        pane.restartBlink();
        if (typeof paste === "string") target.paste(paste);
        else target.pasteImage(paste);
      },
      (error) => pane.feedback(error instanceof PasteRefused ? error.message : "Clipboard read failed"),
    );
  }
}
