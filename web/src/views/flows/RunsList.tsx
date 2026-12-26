//! Runs by what they ask of you: those parked on you, those under way, and the newest ended
//! ones. A row names the run's subject and says where it stands; it opens the run page, and one
//! that needs you also opens its decision. A row's menu and Clear, which removes the done and
//! cancelled runs of the whole list, are in `runActions.ts`. The caller holds the list
//! (`RunsService.watchRuns`) and passes the runs to show.

import { createMemo, createSignal, For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { clearable, isLive, needsYou, runsByAttention, statusLabel } from "../../app/services/runs";
import { agoText } from "../../app/services/tasks";
import type { RunSummary } from "../../protocol/gen/slopworld_pb";
import { useMinuteClock } from "../../ui/clock";
import { Button, EmptyState } from "../../ui/kit/Fields";
import { openMenu } from "../../ui/kit/overlay";
import { useLocalTime } from "../../ui/localTime";
import { openRun } from "../inbox/links";
import { openFlow } from "./flowActions";
import { confirmClear, runMenu } from "./runActions";
import { deadlineText, waitText } from "./runText";

/** Ended runs shown before "Show older". */
const ENDED_SHOWN = 10;

/** Where a run stands, in words. */
export function runState(run: RunSummary, nowMs = Date.now()): string {
  if (run.status === "uncertain") return "interrupted: retry or skip a call";
  const deadline = isLive(run) ? deadlineText(run.deadlineMs, nowMs) : null;
  const state =
    run.status === "needs_you"
      ? "waits for your decision"
      : isLive(run) && run.waitingOn
        ? `waiting for ${waitText(run.waitingOn)}`
        : run.status === "failed" && run.error
          ? `failed: ${run.error}`
          : statusLabel(run.status);
  return deadline ? `${state}, ${deadline}` : state;
}

export function RunsList(props: {
  runs: readonly RunSummary[];
  /** The list spans flows: rows name theirs, and their menus open it. */
  showFlow?: boolean;
  /** The one flow the list is about, named when its runs are cleared. */
  flow?: string;
  /** A project's display name, shown on each row; leave out where the project is known. */
  project?: (id: string) => string;
  empty?: string;
}) {
  const app = useApp();
  const [all, setAll] = createSignal(false);
  const groups = createMemo(() => runsByAttention(props.runs));
  const ended = () => (all() ? groups().ended : groups().ended.slice(0, ENDED_SHOWN));
  const hidden = () => groups().ended.length - ended().length;
  /** Every one of the list, those behind "Show older" included. */
  const cleared = createMemo(() => clearable(props.runs));
  const section = (name: string, title: string, runs: () => readonly RunSummary[]) => (
    <Show when={runs().length}>
      <section class={["runs-group", name]} aria-label={title}>
        <div class="runs-group-head">
          <h2>
            {title} <span class="flows-count">{name === "ended" ? groups().ended.length : runs().length}</span>
          </h2>
          <Show when={name === "ended" && cleared().length}>
            <Button
              title="Remove done and cancelled runs; failed runs stay"
              onClick={() => confirmClear(app, cleared(), props.flow)}
            >
              Clear
            </Button>
          </Show>
        </div>
        <ul>
          <For each={runs()} keyed={(run) => run.id}>
            {(run) => <RunRow run={run()} showFlow={props.showFlow} project={props.project?.(run().project)} />}
          </For>
        </ul>
        <Show when={name === "ended" && hidden() > 0}>
          <Button onClick={() => setAll(true)}>Show {hidden()} older</Button>
        </Show>
      </section>
    </Show>
  );
  return (
    <Show when={props.runs.length} fallback={<EmptyState>{props.empty ?? "No runs yet."}</EmptyState>}>
      <div class="runs-list">
        {section("needs-you", "Needs you", () => groups().needsYou)}
        {section("running", "Running", () => groups().running)}
        {section("ended", "Recent", ended)}
      </div>
    </Show>
  );
}

function RunRow(props: { run: RunSummary; showFlow?: boolean; project?: string }) {
  const app = useApp();
  const now = useMinuteClock();
  const localTime = useLocalTime();
  const subject = () => props.run.subject?.label || props.run.subject?.id || "";
  const details = () =>
    [
      `Run ${props.run.id} of ${props.run.flow}`,
      props.run.calls === 1 ? "1 call" : `${props.run.calls} calls`,
      `started ${localTime(props.run.startedMs)}`,
      `updated ${localTime(props.run.updatedMs)}`,
      props.run.key ? `key ${props.run.key}` : "",
    ]
      .filter(Boolean)
      .join("\n");
  const menu = (event: MouseEvent) => {
    event.preventDefault();
    const { project, flow: name } = props.run;
    // Until the flow list is read, nothing says the flow is gone.
    const flows = app.services.flows.list.value.get()?.flows;
    const flow = {
      listed: !flows || flows.some((each) => each.project === project && each.name === name),
      open: () => openFlow(app, project, name),
    };
    openMenu(event.clientX, event.clientY, runMenu(app, props.run, props.showFlow ? flow : undefined));
  };
  return (
    <li class={["run-item", `status-${props.run.status}`]} onContextMenu={menu}>
      <button type="button" class="run-item-main" title={details()} onClick={() => openRun(app, props.run.id)}>
        <span class="run-dot" aria-hidden="true" />
        <span class="run-item-text">
          <strong>{subject() || props.run.flow}</strong>
          <span class="run-state">{runState(props.run, now())}</span>
        </span>
        <span class="run-item-meta">
          <span>
            <Show when={props.project}>{props.project} · </Show>
            <Show when={props.showFlow && subject()}>{props.run.flow} </Show>#{props.run.id}
          </span>
          <Show when={props.run.mode === "dry_run"}>
            <span class="flows-chip mode-dry_run">dry run</span>
          </Show>
          <span>{agoText(props.run.updatedMs, now())}</span>
        </span>
      </button>
      <Show when={needsYou(props.run)}>
        <Button kind="primary" onClick={() => openRun(app, props.run.id)}>
          Decide
        </Button>
      </Show>
    </li>
  );
}
