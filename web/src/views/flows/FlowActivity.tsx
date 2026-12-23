//! Runs and open decisions about a card or a worktree, for the card panel and the Code screen's
//! checkouts. A run is about a subject when its `subject` link names it; a decision when one of
//! its `about` links (or its run's subject) does. A card counts by ID or key and also through
//! the worktrees it links. The runs come from `RunsService` (every run, one shared list), the
//! decisions from the Inbox, which the top bar follows for the app's life.

import { createMemo, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { isLive, statusLabel } from "../../app/services/runs";
import type { Decision, FlowLink, RunSummary } from "../../protocol/gen/slopworld_pb";
import { useValue } from "../../ui/reactive";
import { openDecision, openRun } from "../inbox/links";
import "./flows.css";

/** What a panel is about: project (ID or name), worktrees (IDs or names) and cards (IDs or keys). */
export interface SubjectRefs {
  readonly projects: readonly string[];
  readonly worktrees: readonly string[];
  readonly cards: readonly string[];
}

/** Whether a link names one of the subjects. */
export function linkMatches(link: Pick<FlowLink, "kind" | "id" | "label"> | undefined, refs: SubjectRefs): boolean {
  if (!link?.id) return false;
  if (link.kind === "worktree") return refs.worktrees.includes(link.id);
  if (link.kind === "card") return refs.cards.includes(link.id) || (!!link.label && refs.cards.includes(link.label));
  return false;
}

const inProject = (project: string, refs: SubjectRefs) => !refs.projects.length || refs.projects.includes(project);

/** Runs about the subjects, live first, newest first. */
export function runsAbout(runs: readonly RunSummary[], refs: SubjectRefs): RunSummary[] {
  return runs
    .filter((run) => inProject(run.project, refs) && linkMatches(run.subject, refs))
    .sort(
      (a, b) =>
        Number(isLive(b)) - Number(isLive(a)) || (a.updatedMs > b.updatedMs ? -1 : a.updatedMs < b.updatedMs ? 1 : 0),
    );
}

/** Open decisions about the subjects, or asked by a run about them. */
export function decisionsAbout(
  decisions: readonly Decision[],
  refs: SubjectRefs,
  runs: readonly RunSummary[] = [],
): Decision[] {
  const runIds = new Set(runsAbout(runs, refs).map(({ id }) => id));
  return decisions.filter(
    (decision) =>
      decision.state === "open" &&
      inProject(decision.project, refs) &&
      (decision.about.some((link) => linkMatches(link, refs)) || (!!decision.run && runIds.has(decision.run))),
  );
}

/** Ended runs shown under the live ones. */
const ENDED_SHOWN = 3;

/** The runs and pending decisions about a subject; nothing at all when there are none. */
export function FlowActivity(props: { refs: SubjectRefs; compact?: boolean }) {
  const app = useApp();
  const { runs, inbox } = app.services;
  const held = runs.watchRuns();
  const list = useValue(held.value);
  const reply = useValue(inbox.inbox.value);
  onSettled(() => {
    const releaseInbox = inbox.retain();
    return () => {
      releaseInbox();
      held.release();
    };
  });
  const about = createMemo(() => runsAbout(list()?.runs ?? [], props.refs));
  const shown = createMemo(() => {
    const live = about().filter(isLive);
    return [
      ...live,
      ...about()
        .filter((run) => !isLive(run))
        .slice(0, ENDED_SHOWN),
    ];
  });
  const pending = createMemo(() => decisionsAbout(reply()?.decisions ?? [], props.refs, list()?.runs ?? []));
  return (
    <Show when={shown().length || pending().length}>
      <section class={["flow-activity", { compact: props.compact }]} aria-label="Flows">
        <Show when={!props.compact}>
          <h3>Flows</h3>
        </Show>
        <For each={pending()} keyed={(decision) => decision.id}>
          {(decision) => (
            <button
              type="button"
              class="flow-activity-row decision"
              title={`Decision pending: ${decision().title}`}
              onClick={() => openDecision(app, decision().id)}
            >
              <span class="flows-chip needs-you">decision pending</span>
              <span class="flow-activity-label">{decision().title}</span>
            </button>
          )}
        </For>
        <For each={shown()} keyed={(run) => run.id}>
          {(run) => (
            <button
              type="button"
              class="flow-activity-row"
              title={`Run ${run().id} of ${run().flow}: ${statusLabel(run().status)}${run().waitingOn ? `, waiting on ${run().waitingOn}` : ""}`}
              onClick={() => openRun(app, run().id)}
            >
              <span class={["flows-chip", "run-status", `status-${run().status}`]}>{statusLabel(run().status)}</span>
              <span class="flow-activity-label">
                {run().flow} <span class="flows-dim">#{run().id}</span>
              </span>
              <Show when={isLive(run()) && run().waitingOn}>
                <span class="flows-dim">{run().waitingOn}</span>
              </Show>
            </button>
          )}
        </For>
      </section>
    </Show>
  );
}
