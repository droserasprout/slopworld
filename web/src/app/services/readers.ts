//! Host reader commands from the daemon's configured tools and this device's reader
//! appearance.
//! Launching the sessions and owning their panes belongs to `views/readers/hostReaders.ts`.

import type { Hub } from "../../hub/hub";
import { codeTheme } from "../../views/readers/codeTheme";
import {
  diffCommand,
  editorCommand,
  filePager,
  highlightEngine,
  pagerCommand,
  themedCommand,
} from "../../views/readers/pagerCommands";
import { requireConnection } from "./connection";
import type { PreferencesService } from "./preferences";

export interface ReaderTools {
  readonly pager: string;
  readonly highlighter: string;
  readonly editor: string;
}

/** Debian installs bat as batcat; the daemon's Auto metadata already knows. */
export function resolveBat(command: string, autoHighlighter: string): string {
  const trimmed = command.trimStart();
  const bat = trimmed === "bat" || (trimmed.startsWith("bat") && /\s/.test(trimmed[3] ?? ""));
  if (!bat || !autoHighlighter.startsWith("batcat ")) return command;
  return command.slice(0, command.length - trimmed.length) + "batcat" + trimmed.slice(3);
}

/** Editable choices (including Auto) resolved to the daemon's host commands. */
export function effectiveTools(
  commands: { pager?: string; highlighter?: string; editor?: string } | undefined,
  auto: { pager?: string; highlighter?: string; editor?: string } | undefined,
): ReaderTools {
  const pager = commands?.pager ?? "";
  const highlighter = commands?.highlighter ?? "";
  const editor = commands?.editor ?? "";
  const autoHighlighter = auto?.highlighter ?? "";
  return {
    pager: pager.trim() === "auto" ? (auto?.pager ?? pager) : resolveBat(pager, autoHighlighter),
    highlighter:
      highlighter.trim() === "auto" ? (auto?.highlighter ?? highlighter) : resolveBat(highlighter, autoHighlighter),
    editor: editor.trim() === "auto" ? (auto?.editor ?? editor) : editor,
  };
}

export class ReadersService {
  constructor(
    readonly hub: Hub,
    private readonly preferences: Pick<PreferencesService, "layers">,
  ) {}

  /** Read the tools at launch: Settings can change them at any time. */
  async tools(): Promise<ReaderTools> {
    const generation = requireConnection(this.hub);
    const reply = await this.hub.call("config", "GET");
    requireConnection(this.hub, generation);
    return effectiveTools(reply.values?.commands, reply.metadata?.autoCommands);
  }

  #lineNumbers(): boolean {
    return this.preferences.layers.get().shared.codeLineNumbers !== false;
  }

  #theme(engine: string): string {
    const value = this.preferences.layers.get().shared[`codeTheme/${engine}`];
    return codeTheme(engine, typeof value === "string" ? value : "");
  }

  pagerCommand(tools: ReaderTools, file: string, line = 0): string {
    let pager = filePager(tools.pager, this.#lineNumbers());
    const engine = highlightEngine(tools.highlighter);
    // Bat reads files itself, so the LESSOPEN highlighter does not style a bat pager.
    if (engine === "bat") pager = themedCommand(pager, this.#theme("bat"));
    return pagerCommand(pager, themedCommand(tools.highlighter, this.#theme(engine)), file, line);
  }

  diffCommand(tools: ReaderTools, command: string): string {
    const batTheme = highlightEngine(tools.highlighter) === "bat" ? this.#theme("bat") : undefined;
    return diffCommand(command, tools.pager, this.#lineNumbers(), batTheme);
  }

  editorCommand(tools: ReaderTools, file: string, line = 0): string {
    return editorCommand(tools.editor, file, line);
  }
}
