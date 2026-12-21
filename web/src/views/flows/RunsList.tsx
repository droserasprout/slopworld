//! Runs grouped by subject, live first: status, current wait and deadline, key, calls, started
//! and updated. A row opens the run page; a run that needs you links its decision. The caller
//! holds the list (`RunsService.watchRuns`) and passes the runs to show.

import { createMemo, createSignal, For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { isLive, runsBySubject, statusLabel } from "../../app/services/runs";
import type { RunSummary } from "../../protocol/gen/slopworld_pb";
import { useMinuteClock } from "../../ui/clock";
import { Button, EmptyState } from "../../ui/kit/Fields";
import { openDecision, openRun } from "../inbox/links";
import { agoText, deadlineText } from "./RunView";

/** Ended runs shown before "Show all". */
const ENDED_SHOWN = 10;

/** The runs to show: every live one, and the newest ended ones up to `ended`. */
export function shownRuns(runs: readonly RunSummary[], ended: number): RunSummary[] {
  const live = runs.filter(isLive);
  const done = runs
    .filter((run) => !isLive(run))
    .sort((a, b) => (a.updatedMs === b.updatedMs ? a.id.localeCompare(b.id) : a.updatedMs > b.updatedMs ? -1 : 1));
  return [...live, ...done.slice(0, ended)];
}

export function RunsList(props: { runs: readonly RunSummary[]; showFlow?: boolean; empty?: string }) {
  const [all, setAll] = createSignal(false);
  const shown = createMemo(() => shownRuns(props.runs, all() ? Number.POSITIVE_INFINITY : ENDED_SHOWN));
  const groups = createMemo(() => runsBySubject(shown()));
  const hidden = () => props.runs.length - shown().length;
  return (
    <Show when={props.runs.length} fallback={<EmptyState>{props.empty ?? "No runs yet."}</EmptyState>}>
      <div class="runs-list">
        <For each={groups()} keyed={(group) => group.key}>
          {(group) => (
            <section class="runs-group">
              <h3>{group().label}</h3>
              <ul>
                <For each={group().runs} keyed={(run) => run.id}>
                  {(run) => <RunRow run={run()} showFlow={props.showFlow} />}
                </For>
              </ul>
            </section>
          )}
        </For>
        <Show when={hidden() > 0}>
          <Button onClick={() => setAll(true)}>Show {hidden()} older runs</Button>
        </Show>
      </div>
    </Show>
  );
}

function RunRow(props: { run: RunSummary; showFlow?: boolean }) {
  const app = useApp();
  const now = useMinuteClock();
  return (
    <li class={["run-item", `status-${props.run.status}`]}>
      <button type="button" class="run-item-main" onClick={() => openRun(app, props.run.id)}>
        <span class={["flows-chip", "run-status", `status-${props.run.status}`]}>{statusLabel(props.run.status)}</span>
        <Show when={props.showFlow}>
          <strong>{props.run.flow}</strong>
        </Show>
        <span class="flows-dim">#{props.run.id}</span>
        <Show when={props.run.mode === "dry_run"}>
          <span class="flows-chip mode-dry_run">dry run</span>
        </Show>
        <Show when={isLive(props.run) && props.run.waitingOn}>
          <span class="run-wait">waiting on {props.run.waitingOn}</span>
        </Show>
        <Show when={isLive(props.run) && deadlineText(props.run.deadlineMs, now())}>
          {(text) => <span class="flows-dim">{text()}</span>}
        </Show>
        <Show when={!isLive(props.run) && props.run.error}>
          <span class="run-error" title={props.run.error}>
            {props.run.error}
          </span>
        </Show>
        <span class="run-item-meta flows-dim">
          <Show when={props.run.key && props.run.key !== props.run.subject?.id}>
            <span title="Key">{props.run.key}</span>
          </Show>
          <span>{props.run.calls === 1 ? "1 call" : `${props.run.calls} calls`}</span>
          <span title={new Date(Number(props.run.startedMs)).toLocaleString()}>
            started {agoText(props.run.startedMs, now())}
          </span>
          <span title={new Date(Number(props.run.updatedMs)).toLocaleString()}>
            updated {agoText(props.run.updatedMs, now())}
          </span>
        </span>
      </button>
      <Show when={props.run.status === "needs_you" && props.run.decision}>
        <Button kind="primary" onClick={() => openDecision(app, props.run.decision)}>
          Decide
        </Button>
      </Show>
    </li>
  );
}
