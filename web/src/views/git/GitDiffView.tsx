import { createEffect, createSignal, For, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import type { GitDiffTarget } from "../../app/services/git";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition, ViewProps } from "../registry";
import "./git.css";

function GitDiffView(props: ViewProps) {
  const app = useApp();
  // Diff panes are keyed by the complete target in the sidebar.
  const params = untrack(() => props.pane.props);
  const target: GitDiffTarget = {
    scope: {
      key: params.key ?? "", projectId: params.projectId ?? "", label: params.label ?? "", project: params.project ?? "",
      worktree: params.worktree ?? "", root: params.root ?? "",
    },
    root: params.repoRoot ?? "",
    side: params.side === "staged" ? "staged" : "unstaged",
    path: params.file || undefined, status: params.status || undefined, source: params.source || undefined,
  };
  const diff = app.services.git.diff(target);
  const text = useValue(diff.value);
  const error = useValue(diff.error);
  const loading = useValue(diff.loading);
  const scopes = useValue(app.services.projects.scopes);
  const scopeReady = () => scopes().some((scope) => scope.key === target.scope.key && scope.root === target.scope.root);
  const [opening, setOpening] = createSignal(false);
  const [openError, setOpenError] = createSignal<string | null>(null);
  const request = useValue(app.services.git.requestedDiff);
  const connection = useValue(app.hub.status);
  const canRun = () => scopeReady() && connection().kind === "connected";
  createEffect(request, (next) => {
    if (next?.pane === props.pane.id && next.generation === app.hub.generation) {
      void diff.refresh();
    }
  });

  return (
    <section class="git-diff">
      <header class="git-toolbar">
        <span>{target.scope.label} · {target.side}</span>
        <Button disabled={loading() || !canRun()} onClick={() => void diff.refresh()}>{text() ? "Reload" : "Load diff"}</Button>
        <Button disabled={opening() || !canRun()} onClick={async () => {
          setOpening(true);
          setOpenError(null);
          try {
            const generation = requireConnection(app.hub);
            const session = await app.services.git.openFullDiff(target);
            const catalog = app.services.sessions.catalog;
            await catalog.refresh();
            requireConnection(app.hub, generation);
            if (!catalog.error.get() && catalog.value.get()?.some((entry) => entry.name === session)) {
              app.workspace.open("terminal", { session });
            } else {
              throw new Error("The diff session is unavailable.");
            }
          } catch (error) {
            setOpenError(describeError(error));
          } finally {
            setOpening(false);
          }
        }}>Open full diff in terminal</Button>
      </header>
      <Status busy={loading() || opening()} error={error() ?? openError()}>
        {!scopeReady() ? "Checkout unavailable" : undefined}
      </Status>
      <Show when={scopeReady() && !error() && text()?.endsWith("[output truncated]")}>
        <Status>The preview reached its size limit. Open the full diff to review the remaining changes.</Status>
      </Show>
      <Show when={scopeReady() && !error() && text()}>
        <pre class="git-patch"><For each={text()?.split("\n")}>{(line) => (
          <span class={{
            added: line.startsWith("+") && !line.startsWith("+++"),
            removed: line.startsWith("-") && !line.startsWith("---"),
            hunk: line.startsWith("@@"),
          }}>{line}{"\n"}</span>
        )}</For></pre>
      </Show>
    </section>
  );
}

export const gitDiffView: ViewDefinition = {
  id: "git-diff",
  title: (props) => props.file ? `Diff · ${props.file}` : `Diff · ${props.side}`,
  tooltip: (props) => `${props.label} · ${props.file || props.side}`,
  component: GitDiffView,
};
