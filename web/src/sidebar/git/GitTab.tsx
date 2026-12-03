import { createMemo, createSignal, For, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { inStaged, inUnstaged, isConflict, type GitOperation } from "../../app/services/git";
import { requireConnection } from "../../app/services/connection";
import type { BrowseScope } from "../../app/services/projects";
import type { GitFile } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, EmptyState, Field, Select, Status, TextArea } from "../../ui/kit/Fields";
import { confirmAction, openDialog } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { ScopePicker } from "../../views/projects/ScopePicker";
import { openFileView } from "../../views/readers/targets";
import type { SidebarTab } from "../registry";
import "../../views/git/git.css";

function GitTab() {
  const service = useApp().services.projects;
  const scopes = useValue(service.selected);
  const error = useValue(service.catalog.error);
  const loading = useValue(service.catalog.loading);
  const [selection, setSelection] = createSignal("");
  const active = createMemo(() => scopes()?.find((scope) => scope.key === selection()) ?? scopes()?.[0]);
  // Key checkout state by identity and path, so a relocated checkout gets a fresh reader.
  const activeKey = () => {
    const scope = active();
    return scope && JSON.stringify([scope.key, scope.project, scope.root]);
  };

  return (
    <div class="git-sidebar">
      <ScopePicker />
      <div class="git-toolbar">
        <Field label="Checkout">
          <Select value={() => active()?.key ?? ""} options={(scopes() ?? []).map((scope) => ({ value: scope.key, label: scope.label }))} onChange={setSelection} />
        </Field>
        <Button disabled={loading()} onClick={() => void service.catalog.refresh()}>Refresh checkouts</Button>
      </div>
      <Status busy={loading()} error={error()} />
      <Show when={!error() && activeKey()} keyed fallback={<Show when={scopes()?.length === 0}><EmptyState>No project checkouts</EmptyState></Show>}>
        {(_key) => <GitCheckout scope={active()!} />}
      </Show>
    </div>
  );
}

function GitCheckout(props: { scope: BrowseScope }) {
  const app = useApp();
  const { services, hub } = app;
  const scope = untrack(() => props.scope);
  const status = services.git.status(scope);
  const snapshot = useValue(status.value);
  const loading = useValue(status.loading);
  const statusError = useValue(status.error);
  const busy = useValue(services.git.busy);
  const connection = useValue(hub.status);
  const [error, setError] = createSignal<string | null>(null);
  const staged = createMemo(() => snapshot()?.files.filter(inStaged) ?? []);
  const unstaged = createMemo(() => snapshot()?.files.filter(inUnstaged) ?? []);
  const unavailable = () => connection().kind !== "connected" || busy() || loading() || !!statusError();
  onSettled(() => {
    const release = status.retain();
    const refresh = setInterval(() => {
      if (!status.loading.get() && !services.git.busy.get()) void status.refresh();
    }, 7000);
    return () => {
      clearInterval(refresh);
      release();
    };
  });

  const mutate = async (root: string, operation: GitOperation) => {
    setError(null);
    try {
      await services.git.mutate(scope, status, root, operation);
    } catch (error) {
      setError(describeError(error));
      throw error;
    }
  };

  const change = (operation: GitOperation) => {
    const root = snapshot()?.root;
    if (root) void mutate(root, operation).catch(() => {});
  };

  const openDiff = (side: "staged" | "unstaged", file?: GitFile) => {
    const root = snapshot()?.root;
    if (!root) return;
    const pane = openFileView(app, "git-diff", {
      ...scope, repoRoot: root, side,
      file: file?.path ?? "", status: file?.status ?? "", source: file?.source ?? "",
    }, ["key", "project", "root", "repoRoot", "side", "file", "status", "source"]);
    services.git.requestDiff(pane);
  };

  return (
    <>
      <Status busy={loading() || busy()} error={statusError() ?? error()} />
      <Show when={!statusError() && snapshot()} keyed>
        {(repo) => (
          <Show when={repo.repo} fallback={<EmptyState>This checkout is outside a Git repository</EmptyState>}>
            <div class="git-summary">
              <strong title={repo.root}>{repo.branch || "Detached HEAD"}</strong>
              <span>{repo.changed.toString()}{repo.truncated ? "+" : ""} changed</span>
              <Show when={repo.countsComplete && !repo.truncated}>
                <span>+{repo.added?.toString() ?? "0"} / −{repo.deleted?.toString() ?? "0"}</span>
              </Show>
            </div>
          </Show>
        )}
      </Show>
      <Show when={!statusError() && snapshot()?.repo}>
        <div class="git-toolbar">
          <Button disabled={busy() || loading()} onClick={() => void status.refresh()}>Refresh</Button>
          <Button disabled={unavailable() || !unstaged().length} onClick={() => change({ case: "stageAll", value: {} })}>Stage all</Button>
          <Button disabled={unavailable() || !staged().length} onClick={() => change({ case: "unstageAll", value: {} })}>Unstage all</Button>
          <Button kind="primary" disabled={unavailable() || !staged().length} onClick={() => {
            const root = snapshot()?.root;
            const generation = hub.generation;
            if (root) openDialog("Commit staged changes", (close) => (
              <CommitForm close={close} submit={(message) => {
                requireConnection(hub, generation);
                return mutate(root, { case: "commit", value: message });
              }} />
            ));
          }}>Commit</Button>
        </div>
        <Show when={snapshot()?.truncated}><Status>Git returned a partial status. Bulk staging still applies to the checkout.</Status></Show>
        <For each={["staged", "unstaged"] as const}>
          {(side) => (
            <details class="git-section" open>
              <summary>{side === "staged" ? "Staged" : "Unstaged"} ({(side === "staged" ? staged() : unstaged()).length})</summary>
              <Button disabled={unavailable()} onClick={() => openDiff(side)}>Diff {side}</Button>
              <ul>
                <For each={side === "staged" ? staged() : unstaged()} keyed={(file) => JSON.stringify([file.path, file.status === "??"])}>
                  {(file) => (
                    <li class="git-change">
                      <button type="button" class="git-file" disabled={unavailable()} onClick={() => openDiff(side, file())} title={file().source ? `${file().source} → ${file().path}` : file().path}>
                        <code>{file().status}</code> {file().path}
                      </button>
                      <div class="git-toolbar">
                        <Button disabled={unavailable()} onClick={() => {
                          const { path, status } = file();
                          change({ case: side === "staged" ? "unstage" : "stage", value: { path, status } });
                        }}>{side === "staged" ? "Unstage" : "Stage"}</Button>
                        <Show when={side === "unstaged" && !isConflict(file())}>
                          <Button kind="danger" disabled={unavailable()} onClick={() => {
                            const { path, status } = file();
                            const root = snapshot()?.root;
                            if (!root) return;
                            const generation = hub.generation;
                            confirmAction("Discard changes", status === "??" ? `Delete the untracked file “${path}”?` : `Restore “${path}” to its staged version?`, "Discard",
                              () => {
                                if (generation !== hub.generation) {
                                  setError("Connection changed. Review Git status before discarding.");
                                  return;
                                }
                                void mutate(root, { case: "discard", value: { path, status } }).catch(() => {});
                              }, true);
                          }}>Discard</Button>
                        </Show>
                      </div>
                    </li>
                  )}
                </For>
              </ul>
            </details>
          )}
        </For>
      </Show>
    </>
  );
}

function CommitForm(props: { close: () => void; submit: (message: string) => Promise<void> }) {
  const [message, setMessage] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  return (
    <form onSubmit={async (e) => {
      e.preventDefault();
      if (busy() || !message().trim()) return;
      setBusy(true);
      setError(null);
      try {
        await props.submit(message().trim());
        props.close();
      } catch (error) {
        setError(describeError(error));
      } finally {
        setBusy(false);
      }
    }}>
      <fieldset disabled={busy()}>
        <Field label="Commit message"><TextArea onInput={setMessage} /></Field>
        <footer class="dialog-actions">
          <Button onClick={props.close}>Cancel</Button>
          <Button type="submit" kind="primary" disabled={!message().trim()}>Commit</Button>
        </footer>
      </fieldset>
      <Status busy={busy()} error={error()} />
    </form>
  );
}

export const gitTab: SidebarTab = {
  id: "git", title: "Git", icon: "⑂", key: "F3", order: 3, component: GitTab,
};
