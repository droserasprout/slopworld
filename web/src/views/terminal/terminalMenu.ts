//! The terminal pane's context menu.
//!
//! Order: a link's actions first when the pointer is on
//! one, then the selection commands, Label, Prompts, Select all, Open beside, Open
//! below, Close pane, and "Back to the live view" while reading history. The Ctrl+click file menu
//! is separate (`pathMenu.ts`).

import type { AppContext } from "../../app/context";
import { sessionOrder } from "../../sidebar/tree/nodes";
import { openViewNodes } from "../../sidebar/tree/policy";
import type { MenuItem } from "../../ui/kit/overlay";
import { findPane, findView, type Side } from "../../workspace/layout";
import { openLabelDialog } from "../agents/SessionDialogs";
import { showActionError } from "../agents/sessionUi";
import { openNewCardDialog } from "../board/NewCardDialog";
import { editLibraryItem } from "../library/LibraryEditor";
import { readerStatus } from "../readers/readerStatus";
import { viewDefinition } from "../registry";

export interface TerminalMenuContext {
  readonly app: AppContext;
  readonly paneId: string;
  readonly session: string;
  /** The URL under the pointer, if any. */
  readonly url?: string;
  /** The selected text, or null without a selection. */
  readonly selection: string | null;
  readonly scrolled: boolean;
  /** Runs an action only if the pane still shows the stream the menu opened on. */
  readonly current: (run: () => void) => () => void;
  openUrl(href: string): void;
  copyText(text: string): void;
  copySelection(): void;
  paste(): void;
  selectAll(): void;
  backToLive(): void;
}

const LINK_LABEL_CHARS = 60;

function shorten(text: string): string {
  return text.length > LINK_LABEL_CHARS ? text.slice(0, LINK_LABEL_CHARS - 1) + "…" : text;
}

export function terminalMenuItems(context: TerminalMenuContext): MenuItem[] {
  const { app, current, session } = context;
  const info = app.hub.sessions.get().find((item) => item.name === session);
  const items: MenuItem[] = [];

  // First when there is one: the pointer is already on it, and the right button is
  // the road for anyone who never learned Ctrl+click.
  if (context.url) {
    const url = context.url;
    items.push(
      { label: "Open " + shorten(url), tip: url, run: current(() => context.openUrl(url)) },
      { label: "Copy link", run: current(() => context.copyText(url)) },
    );
  }

  items.push({ label: "Copy", disabled: context.selection === null, run: current(context.copySelection) });
  // The text is taken now: live output may move the selection while the menu is open.
  const text = context.selection;
  if (text) {
    items.push({
      label: "Save as",
      children: () => [
        { label: "Prompt", run: () => editLibraryItem(undefined, false, undefined, "prompt", { text }) },
        { label: "Shell script", run: () => editLibraryItem(undefined, false, undefined, "shell", { text }) },
        { label: "File action", run: () => editLibraryItem(undefined, false, undefined, "fa", { command: text }) },
        { label: "Card", run: () => openNewCardDialog(text, info?.project) },
      ],
    });
  }
  if (info) {
    items.push({
      label: "Label",
      run: () => {
        const latest = app.hub.sessions.get().find((item) => item.name === session);
        if (latest) openLabelDialog(latest);
      },
    });
  }
  items.push({ label: "Paste", run: current(context.paste) });

  const prompts = (app.services.library.items.value.get() ?? [])
    .filter((item) => item.kind === "prompt" && item.name)
    .map((item) => item.name!);
  items.push({
    label: "Prompts",
    disabled: !info?.runtime?.alive || prompts.length === 0,
    children: () =>
      prompts.map((prompt) => ({
        label: prompt,
        run: current(() => {
          try {
            app.services.library.pastePrompt(prompt, session);
          } catch (error) {
            showActionError("Could not insert the prompt", error);
          }
        }),
      })),
  });
  items.push({ label: "Select all", run: current(context.selectAll) });

  items.push(
    { label: "Open beside", children: () => openBesideItems(app, session, context.paneId, "right") },
    { label: "Open below", children: () => openBesideItems(app, session, context.paneId, "down") },
  );
  items.push({ label: "Close pane", run: () => app.workspace.close(context.paneId) });

  if (context.scrolled) items.push({ label: "Back to the live view", run: current(context.backToLive) });
  return items;
}

/** Other running sessions, then open viewers, to split to `side` of the terminal pane. */
function openBesideItems(app: AppContext, session: string, paneId: string, side: Side): MenuItem[] {
  const sessions: MenuItem[] = openBesideOrder(app)
    .filter((name) => name !== session)
    .map((name) => ({
      label: name,
      run: () => openSessionBeside(app, paneId, name, side),
    }));
  const views: MenuItem[] = openBesideViews(app, paneId, side);
  return sessions.length && views.length
    ? [...sessions, { separator: true, label: "" }, ...views]
    : [...sessions, ...views];
}

/**
 * Shows `name` in a split at `side` of the terminal pane. A session already open in
 * another pane moves there, as a viewer does, rather than being opened twice.
 */
export function openSessionBeside(app: AppContext, paneId: string, name: string, side: Side): void {
  const layout = app.workspace.layout.get();
  const group = layout && findPane(layout, paneId)?.group.id;
  const existing = layout && findView(layout, "terminal", { session: name });
  if (group && existing) app.workspace.move(existing.id, group, side);
  else app.workspace.open("terminal", { session: name }, { side });
}

/** The open viewers (Code's Open list) that can move beside a terminal pane. */
export function openBesideViews(
  app: AppContext,
  paneId: string,
  side: Side,
): { label: string; detail?: string; run: () => void }[] {
  const layout = app.workspace.layout.get();
  const group = layout && findPane(layout, paneId)?.group.id;
  if (!group) return [];
  const scopes = app.services.projects.knownScopes.get();
  return openViewNodes(layout).map(({ paneId: view, view: kind, props }) => {
    const scope = scopes.find(({ key }) => key === props.scope);
    return {
      label: readerStatus(kind, props, { scope })?.title ?? viewDefinition(kind)?.title(props) ?? kind,
      detail: scope?.label,
      // Moves the viewer into a split at `side` of the terminal; a viewer has one pane.
      run: () => {
        app.workspace.setProps(view, { place: "" });
        app.workspace.move(view, group, side);
      },
    };
  });
}

/** Running sessions in sidebar order. */
export function openBesideOrder(app: AppContext): string[] {
  const sessions = app.hub.sessions.get();
  return sessionOrder(app.sidebar.agentRows()).filter(
    (name) => sessions.find((item) => item.name === name)?.runtime?.alive,
  );
}
