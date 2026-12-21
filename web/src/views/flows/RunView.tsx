//! One run's page (`run` view, prop `id`): its status and current wait, the timeline of calls
//! with their results and links, the log, the inputs, what it created, and the actions the
//! daemon offers on it (cancel; retry or skip an uncertain call; reassign fixes to another
//! agent). The source the run is pinned to opens read-only at its current line.
//! `RunsService` owns the detail and the actions.

import { createMemo, createSignal, For, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { isLive, statusLabel } from "../../app/services/runs";
import { compactAge } from "../../app/services/tasks";
import type {
  FlowCallView,
  FlowLink,
  FlowSource,
  RunDetail,
  RunSummary,
  SessionView,
} from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { useMinuteClock } from "../../ui/clock";
import { Button, EmptyState, Status } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { confirmDialog } from "../../ui/kit/prompts";
import { Selector } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { linkOpens, openDecision, openFlowLink } from "../inbox/links";
import type { ViewDefinition, ViewProps } from "../registry";
import { ownerLabel } from "./FlowsView";
import "./flows.css";

export const runView: ViewDefinition = {
  id: "run",
  icon: "flows",
  title: (props) => (props.id ? `Run ${props.id}` : "Run"),
  tooltip: (props) => `Flow run ${props.id ?? ""}`,
  component: RunView,
};

/** A JSON text, indented; text that is not JSON shows as it is. */
export function prettyJson(text: string): string {
  if (!text) return "";
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}

/** A JSON value on one line, cut to `limit` characters. */
export function jsonGist(text: string, limit = 80): string {
  let flat = text;
  try {
    flat = JSON.stringify(JSON.parse(text));
  } catch {
    // Shown as it came.
  }
  return flat.length > limit ? `${flat.slice(0, limit - 1)}…` : flat;
}

/** How long a call took, or has been running. */
export function callDuration(call: Pick<FlowCallView, "startedMs" | "finishedMs">, nowMs = Date.now()): string {
  if (!call.startedMs) return "";
  const end = call.finishedMs === undefined ? nowMs : Number(call.finishedMs);
  const seconds = Math.max(0, Math.round((end - Number(call.startedMs)) / 1000));
  if (seconds < 60) return `${seconds}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ${seconds % 60}s`;
  return `${Math.floor(seconds / 3600)}h ${Math.floor((seconds % 3600) / 60)}m`;
}

/** When a deadline falls, from now. */
export function deadlineText(deadlineMs: bigint | undefined, nowMs = Date.now()): string | null {
  if (deadlineMs === undefined) return null;
  const left = Number(deadlineMs) - nowMs;
  if (left <= 0) return "deadline passed";
  const age = compactAge(nowMs - left, nowMs);
  return age === "now" ? "times out now" : `times out in ${age}`;
}

/** How long ago a moment was: "5m ago", or "just now". */
export function agoText(thenMs: bigint | number, nowMs = Date.now()): string {
  const age = compactAge(thenMs, nowMs);
  return age === "now" ? "just now" : `${age} ago`;
}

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

const when = (ms: bigint | undefined) => (ms ? new Date(Number(ms)).toLocaleString() : "");

function RunView(props: ViewProps) {
  return (
    <Show when={props.pane.props.id} keyed>
      {(id) => <RunPage id={id} />}
    </Show>
  );
}

function LinkChip(props: { link: FlowLink; project?: string }) {
  const app = useApp();
  return (
    <Show
      when={linkOpens(props.link)}
      fallback={
        <span class="run-link" title={props.link.kind}>
          {props.link.label || props.link.id}
        </span>
      }
    >
      <button
        type="button"
        class="run-link"
        title={`Open ${props.link.kind} ${props.link.label || props.link.id}`}
        onClick={() => openFlowLink(app, props.link, props.project)}
      >
        <span class="flows-dim">{props.link.kind}</span> {props.link.label || props.link.id}
      </button>
    </Show>
  );
}

function RunPage(props: { id: string }) {
  const app = useApp();
  const { runs } = app.services;
  const held = runs.watchRun(untrack(() => props.id));
  const detail = useValue(held.value);
  const loading = useValue(held.loading);
  const error = useValue(held.error);
  const [busy, setBusy] = createSignal(false);
  const [actionError, setActionError] = createSignal<string | null>(null);
  const [source, setSource] = createSignal<FlowSource | null | "loading" | "gone">(null);
  const [sourceError, setSourceError] = createSignal<string | null>(null);

  // The detail is held as long as the page shows this run.
  onSettled(() => () => held.release());

  const run = (): RunSummary | undefined => detail()?.run;
  const act = (action: "cancel" | "retry" | "skip" | "reassign", agent?: string) => {
    if (busy()) return;
    setBusy(true);
    setActionError(null);
    void runs
      .act(props.id, action, agent)
      .catch((failure: unknown) => setActionError(describeError(failure)))
      .finally(() => setBusy(false));
  };

  // Tracked, so agents that start (or sessions that arrive) after the page opened are offered.
  const sessions = useValue(app.hub.sessions);
  const agents = createMemo(() =>
    reassignAgents(sessions()).map((session) => ({ value: session.name, label: session.name })),
  );

  const loadSource = (current: RunDetail) => {
    const summary = current.run;
    if (!summary) return;
    setSource("loading");
    setSourceError(null);
    void runs.source(summary.project, summary.flow, current.sourceHash).then(
      (value) => setSource(value ?? "gone"),
      (failure: unknown) => {
        setSource(null);
        setSourceError(describeError(failure));
      },
    );
  };

  return (
    <RunPageBody
      id={props.id}
      detail={detail()}
      loading={loading()}
      error={error()}
      busy={busy()}
      actionError={actionError()}
      agents={agents()}
      source={source()}
      sourceError={sourceError()}
      run={run()}
      onAct={act}
      onSource={() => {
        const current = detail();
        if (current) loadSource(current);
      }}
      onHideSource={() => setSource(null)}
      onFlow={() => {
        const current = run();
        if (current)
          app.workspace.open(
            "flow",
            { project: current.project, name: current.flow },
            { reuseBy: ["project", "name"] },
          );
      }}
      onDecision={(id) => openDecision(app, id)}
    />
  );
}

function RunPageBody(props: {
  id: string;
  detail: RunDetail | null;
  loading: boolean;
  error: string | null;
  busy: boolean;
  actionError: string | null;
  agents: readonly { value: string; label: string }[];
  source: FlowSource | null | "loading" | "gone";
  sourceError: string | null;
  run: RunSummary | undefined;
  onAct: (action: "cancel" | "retry" | "skip" | "reassign", agent?: string) => void;
  onSource: () => void;
  onHideSource: () => void;
  onFlow: () => void;
  onDecision: (id: string) => void;
}) {
  // Deadlines count down on the shared clock while the page stays open.
  const now = useMinuteClock();
  const [agent, setAgent] = createSignal("");
  const uncertain = () => props.run?.status === "uncertain";
  const lastCall = () => props.detail?.calls.at(-1);
  return (
    <section class="run-view">
      <header class="flow-header">
        <div class="flow-title">
          <h1>
            <button type="button" class="run-flow-link" onClick={() => props.onFlow()} disabled={!props.run}>
              {props.run?.flow ?? "Run"}
            </button>{" "}
            <span class="flows-dim">#{props.id}</span>
          </h1>
          <Show when={props.run}>
            {(run) => (
              <span class="flows-dim">
                <span class={["flows-chip", "run-status", `status-${run().status}`]}>{statusLabel(run().status)}</span>
                <Show when={run().mode === "dry_run"}>
                  {" "}
                  <span class="flows-chip mode-dry_run">dry run</span>
                </Show>
                {" · started "}
                {when(run().startedMs)}
                <Show when={run().finishedMs}> · ended {when(run().finishedMs)}</Show>
                {" · owner "}
                {ownerLabel(run().owner)}
                <Show when={run().key}> · key {run().key}</Show>
              </span>
            )}
          </Show>
        </div>
        <Show when={props.run && isLive(props.run)}>
          <Button
            kind="danger"
            disabled={props.busy}
            title="Withdraws its decisions and cancels open tasks it sent; agents and worktrees it created stay."
            onClick={() => confirmDialog("Cancel this run?", () => props.onAct("cancel"), true)}
          >
            Cancel run
          </Button>
        </Show>
      </header>
      <Status busy={props.loading && !props.detail} error={props.detail ? null : props.error} />
      <Show when={props.detail && props.error}>
        <div class="status-line error">Could not read the run again: {props.error}</div>
      </Show>
      <Show when={props.actionError}>
        <div class="status-line error" role="alert">
          {props.actionError}
        </div>
      </Show>
      <Show when={props.run}>
        {(run) => (
          <>
            <Show when={run().subject?.id || run().parent}>
              <div class="run-row">
                <Show when={run().subject?.id}>
                  <span class="flows-dim">About</span> <LinkChip link={run().subject!} project={run().project} />{" "}
                </Show>
                <Show when={run().parent}>
                  <span class="flows-dim">{run().subject?.id ? "started by" : "Started by"}</span>{" "}
                  <LinkChip link={parentLink(run().parent!)} />
                </Show>
              </div>
            </Show>
            <Show when={run().status === "needs_you"}>
              <div class="flow-banner pending">
                <span>This run waits for your decision.</span>
                <Button kind="primary" disabled={!run().decision} onClick={() => props.onDecision(run().decision!)}>
                  Open the decision
                </Button>
              </div>
            </Show>
            <Show when={uncertain()}>
              <div class="flow-banner invalid">
                <span>
                  {lastCall()?.name ?? "A call"} may or may not have happened: the daemon stopped while it ran. Retry
                  it, or record it as skipped and go on.
                </span>
                <Button disabled={props.busy} onClick={() => props.onAct("retry")}>
                  Retry
                </Button>
                <Button disabled={props.busy} onClick={() => props.onAct("skip")}>
                  Skip
                </Button>
              </div>
            </Show>
            <Show when={isLive(run()) && (run().waitingOn || run().deadlineMs !== undefined)}>
              <div class="run-row">
                <Icon slot="time" /> <span>Waiting on {run().waitingOn || "something"}</span>
                <Show when={deadlineText(run().deadlineMs, now())}>
                  {(text) => <span class="flows-dim"> · {text()}</span>}
                </Show>
              </div>
            </Show>
            <Show when={run().error}>
              <div class="status-line error">{run().error}</div>
            </Show>
            <Show when={isLive(run())}>
              <div class="run-row">
                <span class="flows-dim">Send fixes to</span>
                <span class="run-agent-picker">
                  <Selector
                    value={agent}
                    options={props.agents}
                    placeholder="Pick an agent"
                    label="Agent for fixes"
                    onChange={(value) => setAgent(value)}
                  />
                </span>
                <Button disabled={props.busy || !agent()} onClick={() => props.onAct("reassign", agent())}>
                  Reassign
                </Button>
              </div>
            </Show>
          </>
        )}
      </Show>
      <Show when={props.detail}>
        {(detail) => (
          <>
            <section class="run-section" aria-label="Timeline">
              <h2>Timeline</h2>
              <Show when={detail().calls.length} fallback={<EmptyState>No calls yet.</EmptyState>}>
                <ol class="run-timeline">
                  <For each={detail().calls} keyed={(call) => call.idx}>
                    {(call) => <CallRow call={call()} project={props.run?.project} />}
                  </For>
                </ol>
              </Show>
            </section>
            <Show when={detail().created.length}>
              <section class="run-section" aria-label="Created">
                <h2>Created</h2>
                <p class="flows-dim">They stay when the run is cancelled.</p>
                <div class="run-links">
                  <For each={detail().created}>{(link) => <LinkChip link={link} project={props.run?.project} />}</For>
                </div>
              </section>
            </Show>
            <section class="run-section" aria-label="Inputs">
              <h2>Inputs</h2>
              <pre class="run-json">{prettyJson(detail().inputsJson) || "none"}</pre>
            </section>
            <section class="run-section" aria-label="Log">
              <h2>Log</h2>
              <Show when={detail().log.length} fallback={<p class="flows-dim">Nothing printed.</p>}>
                <pre class="run-log">{detail().log.join("\n")}</pre>
              </Show>
            </section>
            <section class="run-section" aria-label="Source">
              <h2>
                Source{" "}
                <span class="flows-dim" title={detail().sourceHash}>
                  at {detail().sourceHash.slice(0, 12)}
                </span>
              </h2>
              <Show
                when={props.source && props.source !== "loading"}
                fallback={
                  <Button
                    disabled={props.source === "loading" || !detail().sourceHash}
                    onClick={() => props.onSource()}
                  >
                    {props.source === "loading" ? "Loading…" : "Show the source this run follows"}
                  </Button>
                }
              >
                <Show
                  when={props.source !== "gone" && (props.source as FlowSource)}
                  fallback={<p class="flows-dim">The daemon no longer keeps this version.</p>}
                >
                  {(shown) => <PinnedSource text={shown().text} line={props.run?.line ?? 0} />}
                </Show>
                <Button onClick={() => props.onHideSource()}>Hide</Button>
              </Show>
              <Show when={props.sourceError}>
                <div class="status-line error">{props.sourceError}</div>
              </Show>
            </section>
          </>
        )}
      </Show>
    </section>
  );
}

export function CallRow(props: { call: FlowCallView; project?: string }) {
  // A running call's duration grows on the shared clock.
  const now = useMinuteClock();
  const failed = () => props.call.error;
  return (
    <li class={["run-call", `state-${props.call.state}`, { failed: failed() }]}>
      <div class="run-call-head">
        <span class="run-call-idx">{props.call.idx}</span>
        <strong class="run-call-name">{props.call.name}</strong>
        <span class="flows-dim">{props.call.state}</span>
        <Show when={props.call.line}>
          <span class="flows-dim">line {props.call.line}</span>
        </Show>
        <span class="flows-dim">{callDuration(props.call, now())}</span>
      </div>
      <Show when={props.call.argsJson && props.call.argsJson !== "{}"}>
        <details class="run-call-part">
          <summary>
            <span class="flows-dim">args</span> <code>{jsonGist(props.call.argsJson)}</code>
          </summary>
          <pre class="run-json">{prettyJson(props.call.argsJson)}</pre>
        </details>
      </Show>
      <Show when={props.call.outcomeJson}>
        <Show when={!failed()} fallback={<div class="run-call-error">{props.call.outcomeJson}</div>}>
          <details class="run-call-part">
            <summary>
              <span class="flows-dim">result</span> <code>{jsonGist(props.call.outcomeJson)}</code>
            </summary>
            <pre class="run-json">{prettyJson(props.call.outcomeJson)}</pre>
          </details>
        </Show>
      </Show>
      <Show when={props.call.links.length}>
        <div class="run-links">
          <For each={props.call.links}>{(link) => <LinkChip link={link} project={props.project} />}</For>
        </div>
      </Show>
    </li>
  );
}

/** The pinned source, numbered, with the run's current line marked. */
function PinnedSource(props: { text: string; line: number }) {
  const lines = () => props.text.split("\n");
  return (
    <ol class="run-source">
      <For each={lines()}>
        {(text, index) => (
          <li
            class={{ current: index() + 1 === props.line }}
            ref={(element) => {
              if (index() + 1 === props.line) queueMicrotask(() => element.scrollIntoView({ block: "nearest" }));
            }}
          >
            <code>{text || " "}</code>
          </li>
        )}
      </For>
    </ol>
  );
}
