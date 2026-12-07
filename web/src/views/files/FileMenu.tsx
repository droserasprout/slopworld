//! Path menus and host/file mutations. Menus capture the checkout
//! and path when they open. Successful mutations refresh Files, Search and Git, since
//! each can show the changed path.

import type { AppContext } from "../../app/context";
import { baseName, checkoutPath, type FileTarget } from "../../app/services/files";
import { writeClipboard } from "../../platform/clipboard";
import type { DesktopApp, LibraryItem } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { fail } from "../../ui/kit/failure";
import type { MenuItem } from "../../ui/kit/overlay";
import { confirmDialog, promptFileName, showAlert } from "../../ui/kit/prompts";
import { groups } from "../../workspace/layout";
import { openFileDiff } from "../git/gitDiffs";
import { codeMirrorEnabled, openCodeFile } from "../readers/codePanes";
import { editFile, type ReaderCollection, viewInPager } from "../readers/hostReaders";
import { fileActionCommand, quote } from "../readers/pagerCommands";
import { openReader } from "../readers/targets";
import { canView, isMarkdown, isText, useNativePreview } from "./fileTypes";
import { nativeAppPickerCommand } from "./nativeAppPicker";

function attempt(title: string, run: () => Promise<unknown>): () => void {
  return () => {
    void run().catch((error: unknown) => fail(title, error));
  };
}

function copy(app: AppContext, text: string): MenuItem["run"] {
  return attempt("Copy failed", () => writeClipboard(app.hub.transport.kind, "clipboard", text));
}

/** File actions and mutations can change what Git, Files and Search show. */
function refreshAfterFileAction(app: AppContext): void {
  app.services.files.refresh();
  app.services.git.requestRefresh();
}

/**
 * Show a file in its reader: Markdown and images natively, other text in the pager.
 */
export function viewFile(
  app: AppContext,
  target: FileTarget,
  line = 0,
  collection: ReaderCollection = "files",
  pinned = false,
): void {
  if (useNativePreview(baseName(target.path), line)) {
    openReader(app, target, line || undefined, collection, pinned);
    return;
  }
  if (codeMirrorEnabled(app)) {
    openCodeFile(app, target, "view", line, collection, pinned);
    return;
  }
  attempt("Could not open the reader", () => viewInPager(app, target, { line, collection, pinned }))();
}

/** A row click: viewable files only. */
export function openFile(app: AppContext, target: FileTarget, pinned = false): void {
  if (canView(baseName(target.path))) viewFile(app, target, 0, "files", pinned);
}

export function editInEditor(app: AppContext, target: FileTarget, line = 0): void {
  if (codeMirrorEnabled(app)) {
    openCodeFile(app, target, "edit", line, "files", true);
    return;
  }
  attempt("Could not open the editor", () => editFile(app, target, line))();
}

/** View / View in pager / Edit (`FilesActions.AddReaderActions`). Git may edit any present file. */
export function readerActions(
  app: AppContext,
  target: FileTarget,
  options: {
    line?: number;
    collection?: ReaderCollection;
    allowNonTextEdit?: boolean;
    nativeSource?: boolean;
  } = {},
): MenuItem[] {
  const name = baseName(target.path);
  const items: MenuItem[] = [];
  if (canView(name)) {
    items.push({ label: "View", run: () => viewFile(app, target, options.line ?? 0, options.collection) });
    if (isMarkdown(name)) {
      items.push({
        label: options.nativeSource ? "View source" : "View in pager",
        run: attempt("Could not open the reader", () => viewInPager(app, target, { collection: options.collection })),
      });
    }
  }
  if (isText(name) || options.allowNonTextEdit) {
    items.push({ label: "Edit", run: () => editInEditor(app, target, options.line ?? 0) });
  }
  return items;
}

/** The "File actions" submenu, when the Library has any (`FilesActions.AddFileActions`). */
export function fileActionItems(app: AppContext, target: FileTarget): MenuItem[] {
  const actions = app.services.library.items.value.get()?.filter((item) => item.kind === "fa") ?? [];
  if (!actions.length) return [];
  return [
    {
      label: "File actions",
      children: () =>
        actions.map((action) => ({
          label: action.name || "File action",
          run: () => runFileAction(app, target, action),
        })),
    },
  ];
}

function runFileAction(app: AppContext, target: FileTarget, action: LibraryItem): void {
  const files = app.services.files;
  const path = checkoutPath(target.scope.root, target.path);
  if (!path) return;
  let command: string;
  try {
    command = fileActionCommand(action.command ?? "", path, target.path || null);
  } catch (error) {
    fail("File action failed", error);
    return;
  }
  const name = action.name || "File action";
  const show = () => {
    void files.runAction(target, command).then(
      (output) => {
        refreshAfterFileAction(app);
        showAlert({ title: `File action: ${name}`, message: output || "Completed without output.", primary: "Close" });
      },
      (error: unknown) => {
        refreshAfterFileAction(app);
        fail("File action failed", error);
      },
    );
  };
  const terminal = () => {
    // A terminal action can keep running: refresh once it starts.
    refreshAfterFileAction(app);
    void files.actionTerminal(target, command).then(
      (session) => app.workspace.open("terminal", { session }, { reuseBy: ["session"] }),
      (error: unknown) => fail("File action failed", error),
    );
  };
  switch (action.mode) {
    case "nothing":
      void files.runAction(target, command).then(
        () => refreshAfterFileAction(app),
        (error: unknown) => {
          refreshAfterFileAction(app);
          fail("File action failed", error);
        },
      );
      return;
    case "show_result":
      show();
      return;
    case "open_terminal":
      terminal();
      return;
    default:
      showAlert({
        title: name,
        message: "Show the result here, or run it in a terminal?",
        primary: "Show result",
        onPrimary: show,
        secondary: "Open terminal",
        onSecondary: terminal,
      });
  }
}

/**
 * "Open in" (`FilesActions.AddOpenIn`): the daemon lists MIME handlers for the path.
 * The list loads when the menu opens, so the submenu is usually ready by hover.
 */
export function openInItems(app: AppContext, target: FileTarget): MenuItem[] {
  if (!app.hub.capabilities.get()?.desktopOpen) return [];
  const path = checkoutPath(target.scope.root, target.path);
  if (!path) return [];
  let apps: readonly DesktopApp[] | undefined;
  let error = "";
  void app.hub.call("openApps", "GET", { query: { path } }).then(
    (reply) => {
      apps = reply.apps;
    },
    (failure: unknown) => {
      error = describeError(failure);
    },
  );
  const launch = (command: string) =>
    attempt("Could not open the file", async () => {
      await app.services.files.runAction(target, command);
    })();
  return [
    {
      label: "Open in",
      children: () => {
        const other: MenuItem[] = [
          { label: "", separator: true },
          { label: "Other", run: () => launch(nativeAppPickerCommand(path)) },
        ];
        if (error) return [{ label: "Could not load applications", disabled: true, tip: error }, ...other];
        if (!apps) return [{ label: "Loading applications", disabled: true }, ...other];
        // `gio launch` takes a desktop-file path, which the daemon resolved for us.
        const rows = apps
          .filter((entry) => entry.id && entry.desktopFile)
          .map((entry) => ({
            label: entry.name,
            run: () =>
              launch(fileActionCommand("gio launch " + quote(entry.desktopFile!) + " {{ absolute_path }}", path)),
          }));
        return [...(rows.length ? rows : [{ label: "No associated applications", disabled: true }]), ...other];
      },
    },
  ];
}

/**
 * The Files row or heading menu (`FilesActions.Menu`). `heading` adds the checkout's
 * host terminal; the checkout root itself can't be renamed or removed.
 */
export function fileMenu(
  app: AppContext,
  target: FileTarget,
  directory: boolean,
  options: {
    heading?: boolean;
    line?: number;
    collection?: ReaderCollection;
    nativeSource?: boolean;
  } = {},
): MenuItem[] {
  const path = checkoutPath(target.scope.root, target.path);
  if (!path) return [];
  const items: MenuItem[] = [{ label: "Copy path", run: copy(app, path) }];
  if (target.path) items.push({ label: "Copy relative path", run: copy(app, target.path) });
  if (options.heading) {
    items.push({
      label: "Terminal (host)",
      run: attempt("Could not open a terminal", async () => {
        const session = await app.services.sessions.shell(target.scope.project, target.scope.worktree);
        app.workspace.open("terminal", { session: session.name }, { reuseBy: ["session"] });
      }),
    });
  }
  items.push(...fileActionItems(app, target));
  if (!directory) items.push(...readerActions(app, target, options));
  if (target.path) {
    items.push(
      { label: "", separator: true },
      { label: "Rename", run: () => rename(app, target) },
      { label: "Remove", run: () => remove(app, target, directory) },
    );
  }
  // The desktop MIME database resolves directories to file managers.
  items.push(...openInItems(app, target));
  if (directory) {
    items.push(
      { label: "", separator: true },
      { label: "New file", run: () => create(app, target, "file") },
      { label: "New folder", run: () => create(app, target, "folder") },
      {
        label: "Shell here",
        run: attempt("Could not open a terminal", async () => {
          const session = await app.services.files.terminal(target, true);
          app.workspace.open("terminal", { session }, { reuseBy: ["session"] });
        }),
      },
    );
  }
  return items;
}

/** Reveal a path in the Files tab. */
export function focusInFiles(app: AppContext, target: FileTarget): void {
  app.services.files.reveal(target);
  app.workspace.revealSidebarTab("files");
}

/** An open-file row: the file menu plus Focus in Files and Diff (`FilesActions.ReaderMenu`). */
export function readerRowMenu(
  app: AppContext,
  target: FileTarget,
  options: {
    line?: number;
    collection?: ReaderCollection;
    nativeSource?: boolean;
  } = {},
): MenuItem[] {
  const items: MenuItem[] = [
    { label: "Focus in Files", run: () => focusInFiles(app, target) },
    ...fileMenu(app, target, false, options),
  ];
  if (app.services.git.changedFile(target)) items.push({ label: "Diff", run: () => openFileDiff(app, target) });
  return items;
}

/** Readers showing `target` or anything under it follow a rename or close on removal. */
function followReaders(app: AppContext, target: FileTarget, renamed?: string): void {
  const layout = app.workspace.layout.get();
  if (!layout) return;
  for (const { panes } of groups(layout)) {
    for (const pane of panes) {
      const fileView =
        pane.view === "code" || pane.view === "reader" || (pane.view === "terminal" && !!pane.props.reader);
      if (!fileView || pane.props.scope !== target.scope.key) continue;
      const path = pane.props.path ?? "";
      if (path !== target.path && !path.startsWith(target.path + "/")) continue;
      if (renamed === undefined || pane.view === "terminal" || pane.props.intent === "diff")
        app.workspace.close(pane.id);
      else {
        const parent = target.path.slice(0, -baseName(target.path).length);
        app.workspace.setProps(pane.id, { ...pane.props, path: parent + renamed + path.slice(target.path.length) });
      }
    }
  }
}

function rename(app: AppContext, target: FileTarget): void {
  const name = baseName(target.path);
  promptFileName(`Rename ${name}`, name, async (next) => {
    await app.services.files.mutate(target, "PUT", next);
    followReaders(app, target, next);
    refreshAfterFileAction(app);
    app.services.search.refresh();
  });
}

function remove(app: AppContext, target: FileTarget, directory: boolean): void {
  const what = directory ? "folder and everything inside it" : "file";
  confirmDialog(
    `Remove ${what} '${baseName(target.path)}'?`,
    attempt("Remove failed", async () => {
      await app.services.files.mutate(target, "DELETE");
      followReaders(app, target);
      refreshAfterFileAction(app);
      app.services.search.refresh();
    }),
    true,
  );
}

function create(app: AppContext, target: FileTarget, kind: "file" | "folder"): void {
  promptFileName(
    kind === "folder" ? "New folder" : "New file",
    kind === "folder" ? "new-folder" : "untitled",
    async (name) => {
      await app.services.files.mutate(target, "POST", name, kind);
      refreshAfterFileAction(app);
    },
  );
}
