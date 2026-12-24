//! One run's page (`run` view, prop `id`): what it does now and, when it waits on you, the
//! decision to answer right there; its calls, newest first; the way it took through the flow it
//! is pinned to; and its inputs, log, what it created and its source. The menu holds what the
//! daemon offers on a live run: send its fixes to another agent, or cancel it. Retry or skip of
//! an interrupted call is a decision like any other. `RunsService` owns the detail and the
//! actions, `InboxService` the decision.

import { createEffect, createMemo, createSignal, For, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { isLive, statusLabel } from "../../app/services/runs";
import { agoText } from "../../app/services/tasks";
import type { FlowLink, FlowSource, RunDetail, RunSummary, SessionView } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { useMinuteClock } from "../../ui/clock";
import { Button, EmptyState, Status } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { showNotice } from "../../ui/kit/notice";
import { type MenuItem, openMenuUnder } from "../../ui/kit/overlay";
import { confirmDialog } from "../../ui/kit/prompts";
import { useValue } from "../../ui/reactive";
import { DecisionCard, RefusalNote } from "../inbox/DecisionCard";
import { openDecision } from "../inbox/links";
import type { ViewDefinition, ViewProps } from "../registry";
import { CallRow } from "./CallRow";
import { callText } from "./callText";
import { FlowDiagramView } from "./FlowDiagramView";
import { LinkChip } from "./LinkChip";
import { deadlineText, prettyJson, waitText } from "./runText";
import "./flows.css";

export const runView: ViewDefinition = {
  id: "run",
  icon: "flows",
  title: (props) => (props.id ? `Run ${props.id}` : "Run"),
  tooltip: (props) => `Flow run ${props.id ?? ""}`,
  component: RunView,
};

/** Agents a run's fixes can go to: configured, non-worker agent sessions on this daemon. */
export function reassignAgents(sessions: readonly SessionView[]): SessionView[] {
  return sessions.filter(
    (session) => !session.host && !session.ephemeral && !session.worker?.enabled && session.launch?.agent,
  );
}

/** The run that started this one, as a link. */
export const parentLink = (id: string): FlowLink => ({
  $typeName: "slopworld.FlowLink",
  kind: "run",
  id,
  label: `run ${id}`,
});

/** The decisions a run asked, by its calls' links. */
export function askedDecisions(detail: Pick<RunDetail, "calls"> | null): Set<string> {
  const links = (detail?.calls ?? []).flatMap((call) => call.links);
  return new Set(links.filter((link) => link.kind === "decision").map(({ id }) => id));
}

const when = (ms: bigint | undefined) => (ms ? new Date(Number(ms)).toLocaleString() : "");

function RunView(props: ViewProps) {
  return (
    <Show when={props.pane.props.id} keyed>
      {(id) => <RunPage id={id} />}
    </Show>
  );
}

type Action = "cancel" | "retry" | "skip" | "reassign";

function RunPage(props: { id: string }) {
  const app = useApp();
  const { runs, inbox } = app.services;
  const id = untrack(() => props.id);
  const held = runs.watchRun(id);
  const detail = useValue(held.value);
  const loading = useValue(held.loading);
  const error = useValue(held.error);
  const [busy, setBusy] = createSignal(false);
  const [actionError, setActionError] = createSignal<string | null>(null);

  // The detail and the Inbox are held as long as the page shows this run.
  onSettled(() => {
    const releaseInbox = inbox.retain();
    return () => {
      releaseInbox();
      held.release();
    };
  });

  const run = (): RunSummary | undefined => detail()?.run;
  const act = (action: Action, agent?: string) => {
    if (busy()) return;
    setBusy(true);
    setActionError(null);
    void runs
      .act(id, action, agent)
      .then(() => {
        if (agent) showNotice(`Fixes of run ${id} now go to ${agent}`, "success");
      })
      .catch((failure: unknown) => setActionError(describeError(failure)))
      .finally(() => setBusy(false));
  };

  // Read when the menu opens, so agents that started after the page opened are offered.
  const actions = (): MenuItem[] => {
    const agents = reassignAgents(app.hub.sessions.get());
    return [
      {
        label: "Send fixes to",
        disabled: !agents.length,
        children: () => agents.map(({ name }) => ({ label: name, run: () => act("reassign", name) })),
      },
      { label: "", separator: true },
      {
        label: "Cancel run",
        danger: true,
        tip: "Withdraws its decisions and cancels open tasks it sent; agents and worktrees it created stay.",
        run: () => confirmDialog("Cancel this run?", () => act("cancel"), true),
      },
    ];
  };

  return (
    <section class="run-view">
      <Status busy={loading() && !detail()} error={detail() ? null : error()} />
      <Show when={run()}>
        {(shown) => (
          <>
            <RunHeader run={shown()} busy={busy()} actions={actions} />
            <Show when={error()}>
              <div class="status-line error">Could not read the run again: {error()}</div>
            </Show>
            <Show when={actionError()}>
              <div class="status-line error" role="alert">
                {actionError()}
              </div>
            </Show>
            <div class="run-columns">
              <div class="run-main">
                <RunNow run={shown()} detail={detail()!} busy={busy()} onAct={act} />
                <section class="run-section" aria-label="Timeline">
                  <h2>
                    Timeline <span class="flows-dim">newest first</span>
                  </h2>
                  <Show when={detail()!.calls.length} fallback={<EmptyState>No calls yet.</EmptyState>}>
                    <ol class="run-timeline">
                      <For each={[...detail()!.calls].reverse()} keyed={(call) => call.idx}>
                        {(call) => <CallRow call={call()} project={shown().project} />}
                      </For>
                    </ol>
                  </Show>
                </section>
              </div>
              <RunFlow run={shown()} detail={detail()!} />
            </div>
          </>
        )}
      </Show>
    </section>
  );
}

function RunHeader(props: { run: RunSummary; busy: boolean; actions: () => MenuItem[] }) {
  const app = useApp();
  const now = useMinuteClock();
  const openFlow = () =>
    app.workspace.open("flow", { project: props.run.project, name: props.run.flow }, { reuseBy: ["project", "name"] });
  return (
    <header class="flow-header">
      <div class="flow-title">
        <h1>
          <button type="button" class="run-flow-link" title="Open the flow" onClick={openFlow}>
            {props.run.flow}
          </button>
          <Show when={props.run.subject?.id}>
            <LinkChip link={props.run.subject!} project={props.run.project} />
          </Show>
        </h1>
        <span class="flow-subline">
          <span class={["flows-chip", "run-status", `status-${props.run.status}`]}>
            {statusLabel(props.run.status)}
          </span>
          <Show when={props.run.mode === "dry_run"}>
            <span class="flows-chip mode-dry_run">dry run</span>
          </Show>
          <span>#{props.run.id}</span>
          <span title={when(props.run.startedMs)}>started {agoText(props.run.startedMs, now())}</span>
          <Show when={props.run.finishedMs}>
            {(ended) => <span title={when(ended())}>ended {agoText(ended(), now())}</span>}
          </Show>
          <Show when={props.run.parent}>{(parent) => <LinkChip link={parentLink(parent())} />}</Show>
        </span>
      </div>
      <Show when={isLive(props.run)}>
        <button
          type="button"
          class="btn plain run-menu"
          aria-label="Run actions"
          aria-haspopup="menu"
          title="Run actions"
          disabled={props.busy}
          onClick={(event) => openMenuUnder(event.currentTarget, props.actions())}
        >
          <Icon slot="ellipsis" />
        </button>
      </Show>
    </header>
  );
}

/** What the run does now: your decision, its wait, or how it ended. */
function RunNow(props: { run: RunSummary; detail: RunDetail; busy: boolean; onAct: (action: Action) => void }) {
  const app = useApp();
  const { inbox } = app.services;
  const now = useMinuteClock();
  const reply = useValue(inbox.inbox.value);
  const refusals = useValue(inbox.refusals);
  const decision = createMemo(() =>
    props.run.decision
      ? reply()?.decisions.find((each) => each.id === props.run.decision && each.state === "open")
      : undefined,
  );
  /** Answers of this run's refused because another came first; their decisions have left the Inbox. */
  const refused = createMemo(() => {
    const asked = askedDecisions(props.detail);
    return [...refusals()].filter(
      ([id, { decision: kept }]) => (asked.has(id) || kept?.run === props.run.id) && id !== decision()?.id,
    );
  });
  const last = () => props.detail.calls.at(-1);
  const step = () => {
    const call = last();
    return call && call.state === "started" ? callText(call).text : "";
  };
  return (
    <section class={["run-now", `status-${props.run.status}`]} aria-label="Now">
      <For each={refused()} keyed={([id]) => id}>
        {(entry) => (
          <div class="flow-banner invalid">
            <RefusalNote refusal={entry()[1]} />
            <Button onClick={() => inbox.forgetRefusal(entry()[0])}>Dismiss</Button>
          </div>
        )}
      </For>
      <Show when={decision()?.id} keyed>
        {(id) => (
          <Show when={decision()}>
            {(open) => <DecisionCard decision={open()} highlighted refusal={refusals().get(id)} />}
          </Show>
        )}
      </Show>
      <Show when={!decision() && props.run.status === "needs_you"}>
        <div class="flow-banner pending">
          <span>This run waits for your decision.</span>
          <Button kind="primary" disabled={!props.run.decision} onClick={() => openDecision(app, props.run.decision)}>
            Open the decision
          </Button>
        </div>
      </Show>
      <Show when={!decision() && props.run.status === "uncertain"}>
        <div class="flow-banner pending">
          <span>
            <strong>{step() || "A call"}</strong> may or may not have happened: the daemon stopped while it ran.
          </span>
          <Button kind="primary" disabled={props.busy} onClick={() => props.onAct("retry")}>
            Retry it
          </Button>
          <Button disabled={props.busy} onClick={() => props.onAct("skip")}>
            Skip it
          </Button>
        </div>
      </Show>
      <Show when={props.run.status === "running" || props.run.status === "waiting"}>
        <div class="flow-banner now">
          <span class="spinner" aria-hidden="true" />
          <span class="run-now-text">
            <strong>{step() || "Between two calls"}</strong>
            <span class="flows-dim">
              {[
                props.run.waitingOn ? `waiting for ${waitText(props.run.waitingOn)}` : "",
                deadlineText(props.run.deadlineMs, now()) ?? "",
              ]
                .filter(Boolean)
                .join(", ")}
            </span>
          </span>
          <For each={last()?.state === "started" ? last()!.links.filter(({ kind }) => kind !== "worktree") : []}>
            {(link) => <LinkChip link={link} project={props.run.project} />}
          </For>
        </div>
      </Show>
      <Show when={props.run.error}>
        <div class="flow-banner invalid">
          <span>{props.run.error}</span>
        </div>
      </Show>
    </section>
  );
}

/** The flow as the run follows it, with the way it took, and the run's records. */
function RunFlow(props: { run: RunSummary; detail: RunDetail }) {
  const app = useApp();
  const { runs } = app.services;
  /** `gone`: the daemon no longer keeps this version. */
  const [source, setSource] = createSignal<FlowSource | null | "gone">(null);
  const [error, setError] = createSignal<string | null>(null);
  const [attempt, setAttempt] = createSignal(0);
  const [jumped, setJumped] = createSignal<{ line: number; path: string } | null>(null);
  const [sourceOpen, setSourceOpen] = createSignal(false);
  // A run is pinned to one version, so this reads once, or again when asked to after a failure.
  const pinned = createMemo(
    () => `${props.run.project}\n${props.run.flow}\n${props.detail.sourceHash}\n${props.run.id}`,
  );
  createEffect(
    () => [pinned(), attempt()] as const,
    ([key]) => {
      const [project = "", flow = "", hash = "", run = ""] = key.split("\n");
      if (!hash) return;
      let current = true;
      setError(null);
      void runs.source(project, flow, hash, run).then(
        (value) => current && setSource(value ?? "gone"),
        (failure: unknown) => current && setError(describeError(failure)),
      );
      return () => {
        current = false;
      };
    },
  );
  const loaded = () => {
    const value = source();
    return value && value !== "gone" ? value : undefined;
  };
  /** The line to mark: the step clicked, else where a live run stands. */
  const at = () => jumped() ?? (isLive(props.run) ? props.run : { line: 0, path: "" });
  const files = () => [
    { path: "", name: `${props.run.flow}.star`, text: loaded()?.text ?? "" },
    ...(loaded()?.loaded ?? []).map(({ path, text }) => ({ path, name: path, text })),
  ];
  const file = () => files().find(({ path }) => path === at().path) ?? files()[0]!;
  return (
    <div class="run-side">
      <section class="run-section" aria-label="Diagram">
        <h2>
          Steps <span class="flows-dim">as this run took them</span>
        </h2>
        <Show when={error()}>
          <div class="status-line error">
            The flow could not be read: {error()} <Button onClick={() => setAttempt((n) => n + 1)}>Try again</Button>
          </div>
        </Show>
        <Show when={source() === "gone"}>
          <p class="flows-dim">The daemon no longer keeps this version of the flow.</p>
        </Show>
        <Show when={loaded()?.diagram}>
          {(diagram) => (
            <FlowDiagramView
              diagram={diagram()}
              trace={{ calls: props.detail.calls, status: props.run.status }}
              onJump={(line, path) => {
                if (!line) return;
                setJumped({ line, path });
                setSourceOpen(true);
              }}
            />
          )}
        </Show>
      </section>
      <section class="run-section run-records" aria-label="Records">
        <Show when={props.detail.created.length}>
          <details>
            <summary>
              Created <span class="flows-count">{props.detail.created.length}</span>
            </summary>
            <p class="flows-dim">They stay when the run is cancelled.</p>
            <div class="run-links">
              <For each={props.detail.created}>{(link) => <LinkChip link={link} project={props.run.project} />}</For>
            </div>
          </details>
        </Show>
        <details>
          <summary>Inputs</summary>
          <pre class="run-json">{prettyJson(props.detail.inputsJson) || "none"}</pre>
          <Show when={props.run.key}>
            <p class="flows-dim">Key {props.run.key}: one live run per value.</p>
          </Show>
        </details>
        <Show when={props.detail.log.length}>
          <details>
            <summary>
              Log <span class="flows-count">{props.detail.log.length}</span>
            </summary>
            <pre class="run-log">{props.detail.log.join("\n")}</pre>
          </details>
        </Show>
        <Show when={loaded()}>
          <details open={sourceOpen()} onToggle={(event) => setSourceOpen(event.currentTarget.open)}>
            <summary title={props.detail.sourceHash}>
              Source <span class="flows-dim">at {props.detail.sourceHash.slice(0, 12)}</span>
            </summary>
            <Show when={sourceOpen()}>
              <Show when={files().length > 1}>
                <nav class="flow-functions" aria-label="Files">
                  <For each={files()}>
                    {(each) => (
                      <button
                        type="button"
                        class={["flow-function", { active: each.path === file().path }]}
                        aria-pressed={each.path === file().path ? "true" : "false"}
                        onClick={() => setJumped({ line: 0, path: each.path })}
                      >
                        {each.name}
                      </button>
                    )}
                  </For>
                </nav>
              </Show>
              <PinnedSource text={file().text} line={file().path === at().path ? at().line : 0} />
            </Show>
          </details>
        </Show>
      </section>
    </div>
  );
}

/** The pinned source, numbered, with one line marked and in view. */
function PinnedSource(props: { text: string; line: number }) {
  let list!: HTMLOListElement;
  createEffect(
    () => props.line,
    (line) => {
      if (line) list.children[line - 1]?.scrollIntoView({ block: "nearest" });
    },
  );
  return (
    <ol class="run-source" ref={list}>
      <For each={props.text.split("\n")}>
        {(text, index) => (
          <li class={{ current: index() + 1 === props.line }}>
            <code>{text || " "}</code>
          </li>
        )}
      </For>
    </ol>
  );
}
