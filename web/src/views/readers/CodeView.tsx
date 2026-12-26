//! Browser file panes. A pinned editor owns its draft until saved or explicitly discarded.
import { createEffect, createMemo, createSignal, onCleanup, Show, untrack } from "solid-js";
import { FAILED_PART, isFailedImport, noteFailedImport } from "../../app/bundleUpdates";
import { useApp } from "../../app/context";
import { baseName } from "../../app/services/files";
import { readClipboard, writeClipboard } from "../../platform/clipboard";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "../../ui/kit/Fields";
import { showNotice } from "../../ui/kit/notice";
import { type MenuItem, openMenu } from "../../ui/kit/overlay";
import { confirmDialog } from "../../ui/kit/prompts";
import { useValue } from "../../ui/reactive";
import { PaneActions } from "../browse/PaneActions";
import type { ViewDefinition, ViewProps } from "../registry";
import type { mountCode } from "./codeMirror";
import { ReaderTitle } from "./ReaderTitle";
import { readerRevisions } from "./readerRefresh";
import { TruncatedNotice } from "./TruncatedNotice";
import "./reader.css";

export const codeView: ViewDefinition = {
  id: "code",
  icon: "edit",
  title: (p) => p.label || baseName(p.path ?? "") || "File",
  component: CodeView,
};

function CodeView(props: ViewProps) {
  const {
    hub,
    workspace,
    services: { projects, files, git, preferences },
  } = useApp();
  const scopes = useValue(projects.knownScopes);
  const layers = useValue(preferences.layers);
  const accepted = useValue(projects.acceptedGeneration);
  const revisions = useValue(readerRevisions);
  const endpoint = useValue(hub.endpointIdentity);
  const status = useValue(hub.status);
  const target = createMemo(() => scopes().find((s) => s.key === props.pane.props.scope), {
    equals: (a, b) => a?.root === b?.root && a?.key === b?.key,
  });
  const edit = () => props.pane.props.intent === "edit" && !truncated();
  const [reload, setReload] = createSignal(0);
  const [dirty, setDirty] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [saving, setSaving] = createSignal(false);
  const [error, setError] = createSignal("");
  const [truncated, setTruncated] = createSignal(false);
  /** What happened on disk to the file under a draft; saving it would be refused. */
  const [conflict, setConflict] = createSignal("");
  const [widget, setWidget] = createSignal<ReturnType<typeof mountCode>>();
  /** The project catalog is current and no longer has this pane's checkout. */
  const gone = () => !target() && accepted() === hub.generation && status().kind === "connected";
  let baseline = "";
  /** A line to jump to once the pane is visible; set when the file or the target changes. */
  let pendingLine: number | undefined;
  let jumped = "";
  let loaded: string | undefined;
  /** A read finished during a save, whose outcome decides what it meant. */
  let recheckAfterSave = false;
  /** Read the file again, once a running save is done. */
  const recheck = () => {
    if (untrack(saving)) recheckAfterSave = true;
    else setReload((n) => n + 1);
  };
  let owner: { scope: string; root: string; endpoint: number | undefined } | undefined;
  let host!: HTMLDivElement;
  createEffect(dirty, (unsaved) => {
    const pane = untrack(() => props.pane.id);
    workspace.setUnsaved(pane, unsaved);
    return () => workspace.setUnsaved(pane, false);
  });
  createEffect(
    () => dirty() || saving(),
    (guard) => {
      if (!guard) return;
      const id = untrack(() => props.pane.id);
      workspace.closeGuards.set(id, () => {
        if (!saving())
          confirmDialog(
            "Close this editor and discard unsaved changes?",
            () => {
              workspace.closeGuards.delete(id);
              workspace.close(id);
            },
            true,
          );
        return false;
      });
      const beforeUnload = (event: BeforeUnloadEvent) => event.preventDefault();
      window.addEventListener("beforeunload", beforeUnload);
      return () => {
        workspace.closeGuards.delete(id);
        window.removeEventListener("beforeunload", beforeUnload);
      };
    },
  );
  onCleanup(() => untrack(widget)?.destroy());
  // Undoing the whole draft leaves nothing to protect, so the editor takes the file's text.
  createEffect(
    () => !dirty() && !!conflict(),
    (stale) => {
      if (stale) setReload((n) => n + 1);
    },
  );

  // Compared item by item: a new pane object, as a changed line target makes, must not
  // reload the file, or the remount would drop the cursor the jump below just placed.
  const source = createMemo(
    () =>
      [
        target(),
        props.pane.props.path,
        props.pane.props.intent,
        props.pane.props.patch,
        props.pane.props.root,
        props.pane.props.checkout,
        accepted(),
        endpoint(),
        reload(),
        revisions().get(props.pane.id),
      ] as const,
    { equals: (a, b) => a.length === b.length && a.every((value, index) => value === b[index]) },
  );
  createEffect(source, ([scope, path, intent, patch, repo, checkout, generation, endpoint]) => {
    let active = true;
    const currentLoad = () => active && generation === hub.generation && endpoint === hub.endpointIdentity.get();
    const editing = intent === "edit";
    const drafting = editing && untrack(dirty);
    const ready = generation === hub.generation && hub.connected;
    // Reconnection, a refreshed catalog or a change on disk must never throw away a draft.
    if (drafting && !(scope && ready)) return;
    // A reload keeps the current view until its replacement is ready, so the pane
    // neither blanks nor jumps while the file travels; only a first load shows progress.
    const replace = (next?: ReturnType<typeof mountCode>) => {
      untrack(widget)?.destroy();
      setWidget(next);
    };
    if (!drafting) {
      setConflict("");
      setError("");
    }
    setBusy(false);
    if (!scope || !ready) return replace();
    // A different file or checkout must never show through while this one loads.
    const sameFile =
      loaded === path && owner?.scope === scope.key && owner.root === scope.root && owner.endpoint === endpoint;
    const previous = sameFile || drafting ? untrack(widget) : undefined;
    if (!previous) replace();
    setBusy(!previous);
    const started = baseline;
    /**
     * Whether the shown editor stays instead of a remount with the text just read. Judged by
     * the draft as it is now: typing, undo or a save may have come while the file travelled.
     */
    const keepEditor = (content: string, head: boolean): boolean => {
      if (!editing || !previous?.editable) return false;
      if (untrack(saving) || baseline !== started) {
        recheck();
        return true;
      }
      // Its own save also reports a change; remounting for it would drop the undo history.
      if (sameFile && !head && previous.text() === content) {
        baseline = content;
        setDirty(false);
        setConflict("");
        return true;
      }
      if (!untrack(dirty)) return false;
      const changed = head || content !== baseline;
      setConflict(changed ? "File changed on disk. Copy your edits, then reload." : "");
      // The notice replaces a refused save's error, and goes once the file is as it was.
      if (changed) setError("");
      return true;
    };
    const load = async () => {
      const current = untrack(() => projects.current(scope));
      if (intent === "diff" && checkout !== current.root)
        throw new Error("The checkout moved. Reopen this diff from Git.");
      const { text: content, truncated: head } =
        intent === "diff"
          ? await hub.call("gitPatch", "POST", { body: { ...JSON.parse(patch ?? "{}"), root: repo } })
          : await files.text({ scope: current, path: path ?? "" });
      const { mountCode } = await import("./codeMirror");
      if (!currentLoad()) return;
      if (keepEditor(content, head)) return;
      // A reload of the same file keeps the reader's place: its scroll and its cursor,
      // which a line jump may have moved while the file travelled.
      const scroll = previous?.scrollTop();
      const cursor = previous?.cursor();
      const focused = previous?.focused();
      replace(
        mountCode(host, {
          text: content,
          path: path ?? "",
          // Saving a head would cut the file short: it opens read-only.
          intent: head && intent === "edit" ? "view" : (intent ?? "view"),
          changed: () => setDirty(widget()?.text() !== baseline),
          save: () => void save(),
          scrollTop: scroll,
          cursor,
        }),
      );
      if (focused) untrack(widget)?.focus();
      setConflict("");
      setError("");
      baseline = content;
      loaded = path;
      setTruncated(head);
      owner = { scope: current.key, root: current.root, endpoint };
    };
    void load()
      .catch((e) => {
        if (!currentLoad()) return;
        noteFailedImport(e);
        const failure = isFailedImport(e) ? FAILED_PART : describeError(e);
        if (!editing || !previous) {
          replace();
          setError(failure);
          return;
        }
        if (untrack(saving)) return recheck();
        // A failed editable reload leaves the original buffer and its undo history.
        const drafted = previous.text() !== baseline;
        setDirty(drafted);
        setConflict(drafted ? `This file could not be read: ${failure}` : "");
        setError(drafted ? "" : failure);
      })
      .finally(() => {
        if (currentLoad()) setBusy(false);
      });
    return () => {
      active = false;
    };
  });
  // A line target moves the cursor once: when the file loads or the target changes.
  // A hidden pane cannot measure, so the jump waits until it is shown; showing the
  // pane again later keeps wherever the reader scrolled.
  createEffect(
    () => [widget(), props.pane.props.path, props.pane.props.line, props.visible()] as const,
    ([view, path, line, visible]) => {
      const key = `${path ?? ""}\n${line ?? ""}`;
      if (view && key !== jumped) {
        jumped = key;
        pendingLine = Number(line);
      }
      if (!view || !visible || pendingLine === undefined) return;
      view.jump(pendingLine);
      pendingLine = undefined;
    },
  );
  async function save() {
    const view = widget(),
      scope = target();
    if (!view || !scope || !edit() || !dirty() || saving()) return;
    setSaving(true);
    setError("");
    try {
      const current = projects.current(scope);
      if (!owner || owner.scope !== current.key || owner.root !== current.root || owner.endpoint !== endpoint())
        throw new Error("The checkout changed. Copy your edits before reopening this file.");
      const text = view.text();
      await files.saveText({ scope, path: props.pane.props.path ?? "" }, baseline, text);
      if (view === widget()) {
        baseline = text;
        setConflict("");
        setDirty(view.text() !== text);
      }
      git.requestRefresh();
    } catch (e) {
      setError(describeError(e));
      // The file may have changed: see whether it did, and say so for as long as it differs.
      recheckAfterSave = true;
    } finally {
      setSaving(false);
      if (recheckAfterSave) setReload((n) => n + 1);
      recheckAfterSave = false;
    }
  }
  /** Our menu in place of the browser's, which a read-only pane would not get at all. */
  function textMenu(event: MouseEvent) {
    const view = widget();
    // The search panel's fields keep the browser's menu (paste, spelling).
    if (!view || (event.target as Element | null)?.closest?.(".cm-panels")) return;
    event.preventDefault();
    const clipboard = hub.transport.kind;
    const selected = view.selection();
    const copy = async () => {
      try {
        await writeClipboard(clipboard, "clipboard", selected.text);
        return true;
      } catch {
        showNotice("Could not copy to the clipboard", "danger");
        return false;
      }
    };
    const items: MenuItem[] = [];
    if (view.editable)
      items.push({
        label: "Cut",
        disabled: !selected.text,
        run: () =>
          void copy().then((copied) => {
            if (copied) selected.cut();
          }),
      });
    items.push({ label: "Copy", disabled: !selected.text, run: () => void copy() });
    if (view.editable)
      items.push({
        label: "Paste",
        run: () =>
          void readClipboard(clipboard, "clipboard")
            .then((text) => view.replaceSelection(text))
            .catch(() => showNotice("Could not read the clipboard", "danger")),
      });
    items.push(
      { label: "", separator: true },
      { label: "Select all", run: () => view.selectAll() },
      { label: "Find", run: () => view.find() },
      { label: "", separator: true },
      // The pane's close guard still asks about unsaved edits.
      { label: "Close pane", run: () => workspace.close(props.pane.id) },
    );
    openMenu(event.clientX, event.clientY, items);
  }
  const goneText = () =>
    dirty() ? "This checkout is no longer available. Copy your edits." : "This checkout is no longer available.";
  function refresh() {
    const read = () => {
      setDirty(false);
      setConflict("");
      setReload((n) => n + 1);
    };
    if (dirty()) confirmDialog("Discard unsaved edits and reload this file?", read, true);
    else read();
  }
  return (
    <section class="file-reader">
      <header class="browse-toolbar reader-toolbar">
        <ReaderTitle pane={props.pane} />
        <Show when={dirty()}>Unsaved changes</Show>
        <Show when={edit()}>
          <Button kind="primary" onClick={() => void save()} disabled={!dirty() || saving() || gone()}>
            Save
          </Button>
        </Show>
        <Button disabled={saving()} onClick={refresh}>
          Reload
        </Button>
        <PaneActions pane={props.pane} />
      </header>
      <Status busy={busy() || saving()} error={gone() ? goneText() : error() || conflict()} />
      <Show when={truncated()}>
        <TruncatedNotice />
      </Show>
      <div
        class={["code-reader", { "hide-numbers": layers().shared.codeLineNumbers === false }]}
        ref={host}
        onContextMenu={textMenu}
      />
    </section>
  );
}
