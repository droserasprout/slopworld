//! The checkouts of the Code screen: each as a heading with its change counts, folded at
//! first. Below it are all its files, or with the switch on Git its Staged and Unstaged trees,
//! and for a linked worktree ahead of the main worktree's branch a Committed tree from their
//! merge base. A checkout with a heading on show follows the daemon's reports of changes to
//! it: agents change working trees without telling the client.

import type { JSX } from "@solidjs/web";
import { createMemo, For, onSettled, Show, untrack } from "solid-js";
import { type AppContext, currentApp, useApp } from "../../app/context";
import type { FileTarget } from "../../app/services/files";
import {
  describeStatus,
  type GitNode,
  type GitRepo,
  type GitStatus,
  hasStaged,
  nodeKey,
  repoFile,
} from "../../app/services/git";
import type { BrowseScope } from "../../app/services/projects";
import { writeClipboard } from "../../platform/clipboard";
import { visiblePoll } from "../../platform/pageVisibility";
import {
  Figure,
  GroupActions,
  HeadingRow,
  NoteRow,
  type RowAct,
  RowActions,
  useEmptyReason,
  useFolds,
} from "../../sidebar/browse/BrowseRows";
import { type CheckoutHeading, checkoutHeadings } from "../../sidebar/browse/checkouts";
import { keyboardRows } from "../../sidebar/browse/keyboardRows";
import { fail } from "../../ui/kit/failure";
import { Icon } from "../../ui/kit/Icon";
import { type MenuItem, openMenu } from "../../ui/kit/overlay";
import { confirmDialog } from "../../ui/kit/prompts";
import { useValue } from "../../ui/reactive";
import {
  editInEditor,
  fileActionItems,
  fileMenu,
  focusInFiles,
  openInItems,
  readerActions,
  viewFile,
} from "../files/FileMenu";
import { canView } from "../files/fileTypes";
import { FlowActivity } from "../flows/FlowActivity";
import { commitStaged, mutateRepo, stageAll, unstageAll } from "../git/gitActions";
import { diffAll, diffCommitted, openNodeDiff } from "../git/gitDiffs";
import { CheckoutStatus } from "../projects/CheckoutStatus";
import { openLandDialog } from "../projects/LandDialog";
import { treeMode } from "./codeScreen";
import { AllFiles } from "./FilesTree";
import { fileIcon } from "./fileIcons";

/** Headings of the selected checkouts: what Fold all folds. */
const allHeadings = (app: AppContext) =>
  checkoutHeadings(app.services.projects.selected.get(), (scope) => scope.branch, true);

/**
 * The keys a heading folds. A project's only checkout shares the project's row, and keeps its
 * fold when a worktree gives it a row of its own.
 */
const foldKeys = ({ key, scope }: CheckoutHeading) => (scope ? [key, scope.key] : [key]);

export const checkoutFolds = {
  allFolded: () => {
    const headings = allHeadings(currentApp());
    return headings.length > 0 && headings.every(({ key }) => currentApp().services.git.headings.isCollapsed(key));
  },
  setAll: (folded: boolean) =>
    currentApp().services.git.headings.setAll(allHeadings(currentApp()).flatMap(foldKeys), folded),
};

export const refreshCheckouts = ({ services: { git, projects, files } }: AppContext) => {
  for (const scope of projects.selected.get()) void git.fetch(scope);
  void projects.catalog.refresh();
  files.refresh();
};

const refreshCheckout = ({ services: { git, files } }: AppContext, scope: BrowseScope) => {
  void git.fetch(scope);
  files.refresh();
};

const INDENT = 11;

export function CheckoutTree() {
  const app = useApp();
  const { git, projects } = app.services;
  const scopes = useValue(projects.selected);
  const repos = useValue(git.repos);
  const folded = useFolds(git.headings);
  const emptyReason = useEmptyReason();
  const headings = () => (repos(), checkoutHeadings(scopes(), (scope) => git.get(scope).branch || scope.branch, true));
  // Folded checkouts too: their headings carry the change counts.
  const shown = () =>
    headings()
      .filter(({ scope, parentKey }) => scope && (!parentKey || !git.headings.isCollapsed(parentKey)))
      .map(({ scope }) => scope!);

  onSettled(() => {
    // Opening the view reads every checkout on show again.
    for (const scope of shown()) void git.fetch(scope);
    git.follow(shown());
    const stop = visiblePoll(app.hub.page, 1000, () => git.follow(shown()));
    return () => {
      stop();
      git.follow([]);
    };
  });

  return (
    <div class="checkout-tree">
      <CheckoutStatus />
      <Show when={!scopes().length}>
        <NoteRow>{emptyReason()}</NoteRow>
      </Show>
      <div class="browse-tree" role="tree" aria-label="Checkouts" ref={keyboardRows}>
        <For each={headings()} keyed={(heading) => heading.key}>
          {(heading) => (
            <Show when={!heading().parentKey || !folded(heading().parentKey!)}>
              <Heading heading={heading()} collapsed={folded(heading().key)} onToggled={() => git.follow(shown())} />
              <Show when={heading().scope && !folded(heading().key)}>
                <Checkout scope={heading().scope!} depth={heading().depth + 1} />
              </Show>
            </Show>
          )}
        </For>
      </div>
    </div>
  );
}

function Heading(props: { heading: CheckoutHeading; collapsed: boolean; onToggled: () => void }) {
  const app = useApp();
  const git = app.services.git;
  const repos = useValue(git.repos);
  const repo = () => (repos(), props.heading.scope ? git.get(props.heading.scope) : undefined);
  const ready = () => !!repo()?.isRepo && !repo()?.error;
  return (
    <HeadingRow
      label={props.heading.label}
      depth={props.heading.depth}
      collapsed={props.collapsed}
      mainCheckout={props.heading.mainCheckout}
      tooltip={ready() ? checkoutTooltip(repo()!) : props.heading.path || props.heading.label}
      onToggle={() => {
        const { key, scope } = props.heading;
        const fold = !git.headings.isCollapsed(key);
        git.headings.setAll(foldKeys(props.heading), fold);
        if (scope && !fold) void git.fetch(scope);
        props.onToggled();
      }}
      onMenu={props.heading.scope ? (x, y) => openMenu(x, y, headMenu(app, props.heading.scope!)) : undefined}
      tail={repo() && ready() ? checkoutTail(repo()!) : undefined}
      actions={
        props.heading.scope ? (
          <GroupActions
            acts={ready() && (repo()!.changed > 0 || !!repo()!.parent?.section) ? ["refresh", "diff"] : ["refresh"]}
            run={(act) => (act === "diff" ? diffHeading(app, repo()!) : refreshCheckout(app, props.heading.scope!))}
          />
        ) : undefined
      }
    />
  );
}

/** The heading's Diff: the working tree while it has changes, else the commits. */
function diffHeading(app: AppContext, repo: GitRepo): void {
  if (repo.changed > 0) diffAll(app, repo.scope);
  else diffCommitted(app, repo.scope);
}

const plural = (count: number, word: string) => `${count} ${word}${count === 1 ? "" : "s"}`;

function checkoutTooltip(repo: GitRepo): string {
  return `${repo.root}\n\n${workingSummary(repo)}${parentSummary(repo)}`;
}

function workingSummary(repo: GitRepo): string {
  if (repo.changed === 0) return "Nothing changed.";
  if (repo.truncated) return `At least ${repo.changed} changes.\n\nThe tree shows the first 2,000 changes.`;
  if (!repo.countsComplete) return `${repo.changed} changed. Line counts unavailable.`;
  return `${repo.changed} changed, ${repo.added} insertions(+), ${repo.deleted} deletions(-)`;
}

function parentSummary(repo: GitRepo): string {
  const parent = repo.parent;
  if (!parent) return "";
  if (!parent.ahead && !parent.behind) return `\n\nEven with ${parent.name}.`;
  let text = parent.ahead
    ? `\n\n${plural(parent.ahead, "commit")} ahead of ${parent.name}${parent.behind ? `, ${parent.behind} behind` : ""}.`
    : `\n\n${plural(parent.behind, "commit")} behind ${parent.name}.`;
  if (parent.section && parent.countsComplete)
    text += `\nCommitted: ${parent.changes.size} files, ${parent.added} insertions(+), ${parent.deleted} deletions(-)`;
  return text;
}

/** The cached shortstat in a checkout heading, after commits ahead of and behind the parent. */
function checkoutTail(repo: GitRepo): JSX.Element {
  const parent = repo.parent;
  return (
    <>
      <Show when={parent && parent.ahead > 0}>
        <Figure tone="dim">{`↑${parent!.ahead}`}</Figure>
      </Show>
      <Show when={parent && parent.behind > 0}>
        <Figure tone="faint">{`↓${parent!.behind}`}</Figure>
      </Show>
      {workingTail(repo)}
    </>
  );
}

function workingTail(repo: GitRepo): JSX.Element {
  if (repo.changed === 0) return repo.parent?.ahead ? undefined : <Figure tone="faint">clean</Figure>;
  return (
    <>
      <Figure tone="dim">{`${repo.changed}${repo.truncated ? "+" : ""}`}</Figure>
      <Show when={repo.added > 0}>
        <Figure tone="yes">{`+${repo.added}`}</Figure>
      </Show>
      <Show when={repo.deleted > 0}>
        <Figure tone="bad">{`-${repo.deleted}`}</Figure>
      </Show>
    </>
  );
}

function bodyNote(repo: GitRepo): string | undefined {
  if (repo.loading && !repo.asked) return "Loading Git status";
  if (repo.error) return repo.error;
  if (!repo.asked) return "not read yet";
  if (!repo.isRepo) return "not a git repository";
  return repo.sections.length || repo.parent?.section ? undefined : "No changes";
}

function Checkout(props: { scope: BrowseScope; depth: number }) {
  const {
    services: { git, preferences },
  } = useApp();
  const layers = useValue(preferences.layers);
  const repos = useValue(git.repos);
  const repo = () => (repos(), git.get(props.scope));
  return (
    <>
      <Show when={props.scope.worktree !== "main"}>
        <div class="git-flow-activity" style={{ "--depth": String(props.depth) }}>
          <FlowActivity
            compact
            refs={{
              projects: [props.scope.projectId, props.scope.project],
              worktrees: [props.scope.worktree, props.scope.name],
              cards: [],
            }}
          />
        </div>
      </Show>
      <Show when={treeMode(layers()) === "git"} fallback={<AllFiles scope={props.scope} depth={props.depth} />}>
        <Show when={bodyNote(repo())}>
          <NoteRow depth={props.depth} tone={repo().error ? "danger" : "faint"}>
            {bodyNote(repo())}
          </NoteRow>
        </Show>
        <Show when={repo().isRepo && !repo().error}>
          <For each={repo().sections} keyed={nodeKey}>
            {(node) => <NodeRows repo={repo()} node={node()} depth={props.depth} />}
          </For>
          <Show when={repo().parent?.section}>
            {(node) => <NodeRows repo={repo()} node={node()} depth={props.depth} />}
          </Show>
        </Show>
      </Show>
    </>
  );
}

/**
 * A row and what is unfolded under it. The row outlives its `node`: a changed file gives its
 * folders and section new objects, and remounting them would drop the keyboard's row.
 * `inSection`: below a Staged, Unstaged or Committed row, one tree level deeper than drawn.
 */
function NodeRows(props: { repo: GitRepo; node: GitNode; depth: number; inSection?: boolean }) {
  const app = useApp();
  const git = app.services.git;
  const folded = useFolds(git.nodes);
  const key = () => `${props.repo.scope.key}\n${nodeKey(props.node)}`;
  const open = () => !folded(key());
  const expandable = () => props.node.section || (props.node.directory && props.node.kids.length > 0);
  const act = (action: RowAct) => runAct(app, props.repo, props.node, action);
  // Every poll replaces the repo object; rebuild the figures only when what they show changed.
  const tailInputs = createMemo(() => tailKey(props.repo, props.node));
  const tail = createMemo(() => {
    const node = props.node;
    tailInputs();
    return untrack(() => rowTail(props.repo, node));
  });
  return (
    <>
      <div
        role="treeitem"
        tabindex="-1"
        aria-level={props.depth + (props.inSection ? 2 : 1)}
        aria-expanded={expandable() ? (open() ? "true" : "false") : undefined}
        class={["browse-row", { directory: props.node.directory, section: props.node.section }]}
        style={{ "padding-inline-start": `calc(var(--space-2) + ${props.depth * INDENT}px)` }}
        title={
          props.node.section
            ? "Click to fold or expand."
            : props.node.directory && props.node.status.unknown
              ? undefined
              : `${props.node.rel}\n\n${describeStatus(props.node.status)}`
        }
        onClick={() => {
          if (expandable()) git.nodes.toggle(key());
          else if (!props.node.directory) openNodeDiff(app, props.repo, props.node);
        }}
        onDblClick={() => {
          if (!expandable() && !props.node.directory) openNodeDiff(app, props.repo, props.node, true);
        }}
        onContextMenu={(event) => {
          event.preventDefault();
          openMenu(event.clientX, event.clientY, rowMenu(app, props.repo, props.node));
        }}
      >
        <span class="browse-chevron" aria-hidden="true">
          {expandable() ? <Icon slot={open() ? "chevron_down" : "chevron_right"} /> : ""}
        </span>
        <Show when={!props.node.section}>
          <img class="browse-file-icon" src={fileIcon(props.node.name, props.node.directory)} alt="" />
        </Show>
        <span class={["browse-label", props.node.section ? sectionClass(props.node) : undefined]}>
          {props.node.name}
        </span>
        <Show when={sectionStep(props.repo, props.node)}>
          {(step) => (
            <button
              type="button"
              class="browse-step"
              title={step().tip}
              onClick={(event) => {
                event.stopPropagation();
                step().run(app);
              }}
            >
              {step().label}
            </button>
          )}
        </Show>
        <Show when={tail()}>
          <span class="browse-tail replaceable">{tail()}</span>
        </Show>
        <span class="browse-hover">
          <RowActions acts={rowActs(props.node)} run={act} />
        </span>
      </div>
      <Show when={expandable() && open()}>
        <For each={props.node.kids} keyed={nodeKey}>
          {(kid) => (
            <NodeRows
              repo={props.repo}
              node={kid()}
              depth={props.node.section ? props.depth : props.depth + 1}
              inSection={props.inSection || props.node.section}
            />
          )}
        </For>
      </Show>
    </>
  );
}

/** The next step for a section: commit what is staged, land what a worktree committed. */
function sectionStep(
  repo: GitRepo,
  node: GitNode,
): { label: string; tip: string; run: (app: AppContext) => void } | undefined {
  if (!node.section) return undefined;
  const { scope } = repo;
  if (node.committed)
    return scope.worktree && scope.worktree !== "main"
      ? {
          label: "Land…",
          tip: `Land ${scope.name} on ${repo.parent?.name ?? "the main branch"}`,
          run: (app) => openLandDialog(app, { project: scope.project, id: scope.worktree, label: scope.label }),
        }
      : undefined;
  return node.staged
    ? { label: "Commit…", tip: "Commit the staged changes", run: (app) => commitStaged(app, scope) }
    : undefined;
}

const sectionClass = (node: GitNode) =>
  node.committed ? "git-committed" : node.staged ? "git-staged" : "git-unstaged";

const markTone = (status: GitStatus): "faint" | "bad" | "yes" | "warn" =>
  status.unknown || status.untracked ? "faint" : status.unmerged ? "bad" : status.isStaged ? "yes" : "warn";

/** What `rowTail` reads from the repo besides the node itself. */
function tailKey(repo: GitRepo, node: GitNode): string {
  if (node.section) {
    const parent = repo.parent;
    return node.committed && parent
      ? `${parent.changes.size} ${parent.truncated} ${parent.countsComplete} ${parent.added} ${parent.deleted}`
      : "";
  }
  return String(node.committed ? !!repo.parent?.countsComplete : repo.countsComplete && !repo.truncated);
}

/** Status mark and line counts; a Committed section counts its commits. */
function rowTail(repo: GitRepo, node: GitNode): JSX.Element | undefined {
  if (node.section) {
    const parent = repo.parent;
    if (!node.committed || !parent) return;
    return (
      <>
        <Figure tone="dim">{`${parent.changes.size}${parent.truncated ? "+" : ""}`}</Figure>
        <Show when={parent.countsComplete && parent.added > 0}>
          <Figure tone="yes">{`+${parent.added}`}</Figure>
        </Show>
        <Show when={parent.countsComplete && parent.deleted > 0}>
          <Figure tone="bad">{`-${parent.deleted}`}</Figure>
        </Show>
      </>
    );
  }
  const status = node.status;
  // Folders carry a status only when Git reports the folder itself, with no line counts.
  if (node.directory) return status.unknown ? undefined : <Figure tone={markTone(status)}>{status.mark}</Figure>;
  // A file staged and changed again shows only its side's letter.
  if (status.needsStage && status.isStaged) {
    return <Figure tone={node.staged ? "yes" : "warn"}>{node.staged ? status.staged : status.worktree}</Figure>;
  }
  return (
    <>
      <Figure tone={markTone(status)}>{status.mark}</Figure>
      <Show
        when={node.added < 0 && (node.committed ? repo.parent?.countsComplete : repo.countsComplete && !repo.truncated)}
      >
        <Figure tone="faint">bin</Figure>
      </Show>
      <Show when={node.added > 0}>
        <Figure tone="yes">{`+${node.added}`}</Figure>
      </Show>
      <Show when={node.deleted > 0}>
        <Figure tone="bad">{`-${node.deleted}`}</Figure>
      </Show>
    </>
  );
}

const canDiscard = (node: GitNode) =>
  !node.staged &&
  !node.directory &&
  !node.section &&
  !node.status.unknown &&
  !node.status.unmerged &&
  (node.status.untracked || "MDT".includes(node.status.worktree));

/** Every change offers Diff; present files Edit, viewable ones View. Commits only diff. */
function rowActs(node: GitNode): RowAct[] {
  if (node.committed) {
    if (node.section) return ["diff"];
    if (node.directory) return [];
    const acts: RowAct[] = ["diff"];
    if (node.status.present) acts.push("edit");
    if (node.status.present && canView(node.name)) acts.push("view");
    return acts;
  }
  const acts: RowAct[] = [node.staged ? "unstage" : "stage"];
  if (node.directory || node.section) return acts;
  acts.push("diff");
  if (canDiscard(node)) acts.push("discard");
  if (!node.status.present) return acts;
  acts.push("edit");
  if (canView(node.name)) acts.push("view");
  return acts;
}

/** The row's file as a checkout target, when the repository path is inside the checkout. */
function fileTarget(repo: GitRepo, rel: string): FileTarget | undefined {
  const abs = `${repo.root.replace(/\/+$/, "")}/${rel}`;
  const prefix = repo.scope.root.replace(/\/+$/, "") + "/";
  return abs.startsWith(prefix) ? { scope: repo.scope, path: abs.slice(prefix.length) } : undefined;
}

const selection = (node: GitNode) => ({ path: node.rel, status: node.directory ? undefined : node.status.pair });

function stage(app: AppContext, repo: GitRepo, node: GitNode, staged: boolean): void {
  if (node.section) {
    if (staged) mutateRepo(app, repo, { case: "unstageAll", value: {} }, "unstaged all changes");
    else mutateRepo(app, repo, { case: "stageAll", value: {} }, "staged all changes");
    return;
  }
  mutateRepo(
    app,
    repo,
    { case: staged ? "unstage" : "stage", value: selection(node) },
    `${staged ? "unstaged" : "staged"} ${node.rel}`,
  );
}

function discard(app: AppContext, repo: GitRepo, node: GitNode): void {
  const effect = node.status.untracked ? "Delete the untracked file" : "Restore the indexed version of";
  confirmDialog(
    `${effect} ${node.rel} in ${repo.root}? Working file changes will be lost.`,
    () => {
      const current = app.services.git.known(repo.scope.key);
      if (current?.root !== repo.root || repoFile(current, node.rel, node.staged)?.status !== node.status.pair) {
        fail("Git", "Git status changed. Review the file again.");
        return;
      }
      mutateRepo(app, current, { case: "discard", value: selection(node) }, `discarded ${node.rel}`);
    },
    true,
  );
}

function runAct(app: AppContext, repo: GitRepo, node: GitNode, action: RowAct): void {
  const target = fileTarget(repo, node.rel);
  switch (action) {
    case "stage":
      stage(app, repo, node, false);
      break;
    case "unstage":
      stage(app, repo, node, true);
      break;
    case "discard":
      discard(app, repo, node);
      break;
    case "view":
      if (target) viewFile(app, target);
      break;
    case "edit":
      if (target) editInEditor(app, target);
      break;
    case "diff":
      if (node.committed && node.section) diffCommitted(app, repo.scope);
      else openNodeDiff(app, repo, node);
      break;
  }
}

/** The checkout heading menu, for what the switch shows below it. */
function headMenu(app: AppContext, scope: BrowseScope): MenuItem[] {
  const git = app.services.git;
  if (treeMode(app.services.preferences.layers.get()) === "files")
    return [
      { label: "Refresh", run: () => refreshCheckout(app, scope) },
      ...fileMenu(app, { scope, path: "" }, true, { heading: true }),
    ];
  const items: MenuItem[] = [{ label: "Refresh", run: () => refreshCheckout(app, scope) }];
  const repo = git.known(scope.key);
  if (repo) {
    items.push({
      label: "Copy repository path",
      run: () => void writeClipboard(app.hub.transport.kind, "clipboard", repo.root),
    });
    if (repo.changed > 0) items.push({ label: "Stage all", run: () => stageAll(app, scope) });
    if (hasStaged(repo)) {
      items.push(
        { label: "Unstage all", run: () => unstageAll(app, scope) },
        { label: "Commit staged changes", run: () => commitStaged(app, scope) },
      );
    }
    if (repo.changed > 0) items.push({ label: "Diff all", run: () => diffAll(app, scope) });
    if (repo.parent?.section)
      items.push({ label: `Diff against ${repo.parent.name}`, run: () => diffCommitted(app, scope) });
  }
  if (scope.worktree && scope.worktree !== "main")
    items.push({
      label: "Land…",
      run: () => openLandDialog(app, { project: scope.project, id: scope.worktree, label: scope.label }),
    });
  items.push(...fileActionItems(app, { scope, path: "" }));
  items.push({
    label: "Terminal (host)",
    run: () =>
      void app.services.sessions.shell(scope.project, scope.worktree).then(
        (session) => app.workspace.open("terminal", { session: session.name }, { reuseBy: ["session"] }),
        (error: unknown) => fail("Could not open a terminal", error),
      ),
  });
  return items;
}

/** A change row's menu. */
function rowMenu(app: AppContext, repo: GitRepo, node: GitNode): MenuItem[] {
  if (node.committed && node.section) {
    return [{ label: `Diff against ${repo.parent?.name ?? "parent"}`, run: () => diffCommitted(app, repo.scope) }];
  }
  if (node.section) {
    return [
      node.staged
        ? { label: "Unstage all", run: () => stage(app, repo, node, true) }
        : { label: "Stage all", run: () => stage(app, repo, node, false) },
    ];
  }
  const abs = `${repo.root.replace(/\/+$/, "")}/${node.rel}`;
  const target = fileTarget(repo, node.rel);
  const copy = (text: string) => () => void writeClipboard(app.hub.transport.kind, "clipboard", text);
  const items: MenuItem[] = [];
  if (!node.directory && target) items.push({ label: "Focus in Files", run: () => focusInFiles(app, target) });
  items.push({ label: "Copy path", run: copy(abs) }, { label: "Copy relative path", run: copy(node.rel) });
  if (target) items.push(...fileActionItems(app, target), ...openInItems(app, target));
  if (!node.committed)
    items.push(
      node.staged
        ? { label: "Unstage", run: () => stage(app, repo, node, true) }
        : { label: "Stage", run: () => stage(app, repo, node, false) },
    );
  if (!node.committed && canDiscard(node)) items.push({ label: "Discard", run: () => discard(app, repo, node) });
  if (!node.directory && node.status.present && target)
    items.push(...readerActions(app, target, { allowNonTextEdit: true }));
  if (!node.directory || node.kids.length > 0) items.push({ label: "Diff", run: () => openNodeDiff(app, repo, node) });
  return items;
}
