//! File actions capture checkout and path at menu-open time.

import { createSignal } from "solid-js";
import type { AppContext } from "../../app/context";
import { baseName, checkoutPath, type FileTarget } from "../../app/services/files";
import { writeClipboard } from "../../platform/clipboard";
import type { LibraryItem } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Field, Status } from "../../ui/kit/Fields";
import { openDialog, openMenu, type MenuItem } from "../../ui/kit/overlay";
import { groups } from "../../workspace/layout";
import { openReader } from "../readers/targets";

function report(title: string, detail: string): void {
  openDialog(title, (close) => <>
    <pre class="file-action-output">{detail}</pre>
    <footer class="dialog-actions"><Button onClick={close}>Close</Button></footer>
  </>);
}

export function showFileMenu(app: AppContext, target: FileTarget, directory: boolean, x: number, y: number, line?: number): void {
  const files = app.services.files;
  const path = checkoutPath(target.scope.root, target.path);
  if (!path) return;
  const invoke = (title: string, run: () => Promise<unknown>) =>
    () => { void run().catch((error: unknown) => report(title, describeError(error))); };
  const terminal = async (template?: string) => {
    const session = await files.terminal(target, directory, template);
    app.workspace.open("terminal", { session }, { reuseBy: ["session"] });
  };
  const change = (method: "POST" | "PUT" | "DELETE", kind?: "file" | "folder") => () => {
    const title = method === "PUT" ? "Rename" : method === "DELETE" ? "Remove" : kind === "file" ? "New file" : "New folder";
    openDialog(title, (close) => <PathDialog {...{ title, method, path, close }}
      run={async (name) => {
        await files.mutate(target, method, name, kind);
        app.services.search.refresh();
        if (method === "POST") return;
        const layout = app.workspace.layout.get();
        if (!layout) return;
        for (const { panes } of groups(layout)) {
          for (const pane of panes) {
            if (pane.view !== "reader" || pane.props.scope !== target.scope.key) continue;
            const path = pane.props.path;
            if (path !== target.path && !path?.startsWith(target.path + "/")) continue;
            if (method === "DELETE") app.workspace.close(pane.id);
            else {
              const parent = target.path.slice(0, -baseName(target.path).length);
              app.workspace.setProps(pane.id, { ...pane.props, path: parent + name + path.slice(target.path.length) });
            }
          }
        }
      }} />);
  };

  const items: MenuItem[] = directory
    ? [
      { label: "New file", run: change("POST", "file") },
      { label: "New folder", run: change("POST", "folder") },
    ]
    : [{ label: "Open reader", run: () => openReader(app, target, line, line ? "search" : "files") }];
  items.push(
    { label: directory ? "Shell here" : "Shell in parent folder", run: invoke("Open terminal", () => terminal()) },
    { label: "Copy absolute path", run: invoke("Copy path", () => writeClipboard(app.hub.transport.kind, "clipboard", path)) },
    { label: "Copy relative path", run: invoke("Copy path", () => writeClipboard(app.hub.transport.kind, "clipboard", target.path || ".")) },
  );
  if (target.path) items.push(
    { label: "Rename", run: change("PUT") },
    { label: "Remove", danger: true, run: change("DELETE") },
  );
  const actions = fileActionItems(app, target, directory);
  if (actions.length) items.push({ label: "", separator: true }, ...actions);
  openMenu(x, y, items);
}

/** Library file actions for a target (`FilesBrowser.Actions.AddFileActions`). */
export function fileActionItems(app: AppContext, target: FileTarget, directory: boolean): MenuItem[] {
  const files = app.services.files;
  const invoke = (title: string, run: () => Promise<unknown>) =>
    () => { void run().catch((error: unknown) => report(title, describeError(error))); };
  const terminal = async (template?: string) => {
    const session = await files.terminal(target, directory, template);
    app.workspace.open("terminal", { session }, { reuseBy: ["session"] });
  };
  const runAction = (item: LibraryItem) => {
    const title = item.name || "File action";
    const output = invoke(title, async () => {
      const result = await files.runAction(target, item.command ?? "");
      if (item.mode !== "nothing") report(title, result || "Completed without output.");
    });
    const launch = invoke(title, () => terminal(item.command));
    if (item.mode === "open_terminal") launch();
    else if (!item.mode || item.mode === "ask") openDialog(title, (close) => (
      <footer class="dialog-actions">
        <Button onClick={() => { close(); output(); }}>Show result</Button>
        <Button onClick={() => { close(); launch(); }}>Open terminal</Button>
      </footer>
    ));
    else output();
  };
  const actions = app.services.library.items.value.get()?.filter((item) => item.kind === "fa" && item.command) ?? [];
  return actions.map((item) => ({ label: item.name || "File action", run: () => runAction(item) }));
}

function PathDialog(props: {
  title: string; method: "POST" | "PUT" | "DELETE"; path: string; close: () => void; run: (name?: string) => Promise<void>;
}) {
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  let running = false;
  return (
    <form class="project-form" onSubmit={async (event) => {
      event.preventDefault();
      if (running) return;
      running = true;
      setBusy(true);
      setError("");
      const name = new FormData(event.currentTarget).get("name");
      try {
        await props.run(typeof name === "string" ? name : undefined);
        props.close();
      } catch (failure) {
        setError(describeError(failure));
      } finally {
        running = false;
        setBusy(false);
      }
    }}>
      {props.method === "DELETE"
        ? <p>Remove {props.path}?</p>
        : <Field label="Name">
          <input class="input mono" name="name" value={props.method === "PUT" ? baseName(props.path) : ""} required />
        </Field>}
      <Status busy={busy()} error={error()} />
      <footer class="dialog-actions">
        <Button onClick={props.close}>Cancel</Button>
        <Button kind={props.method === "DELETE" ? "danger" : "primary"} disabled={busy()} type="submit">{props.title}</Button>
      </footer>
    </form>
  );
}
