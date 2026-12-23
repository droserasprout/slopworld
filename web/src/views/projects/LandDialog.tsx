//! The Land dialog: a dry run first, then Land. It shows the commits, every blocker with
//! its fix and, where the daemon offers one, an override toggle; the planned steps; and
//! after a land, each step with the Git commands of a failed one. The worktree row, the
//! The Code screen's checkout menu and a card's worktree link open it. It also lists the checks
//! land judged, runs them and shows their logs. `landModel.ts` reads the replies; the
//! daemon decides readiness and rechecks everything when Land runs.

import { createSignal, For, onCleanup, onSettled, Show } from "solid-js";
import type { AppContext } from "../../app/context";
import type { LandReply } from "../../protocol/gen/slopworld_pb";
import { Button, Checkbox, Field, Status, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { useSubmission } from "../../ui/kit/submission";
import {
  blockerViews,
  canLand,
  checkViews,
  isLandOutcome,
  type LandOverrides,
  landOptions,
  NO_OVERRIDES,
  outcome,
  rangeLabel,
  reconcileOverrides,
  runsEnded,
  short,
  stepViews,
} from "./landModel";

/** How often the dialog reads the runs it started until they end. */
const RUN_POLL_MS = 3000;

export interface LandTarget {
  /** The project's name, as requests name it. */
  readonly project: string;
  /** The worktree's ID. */
  readonly id: string;
  readonly label: string;
}

export function openLandDialog(app: AppContext, target: LandTarget): void {
  openDialog(`Land ${target.label}`, (close) => <LandDialog app={app} target={target} close={close} />, {
    resizable: true,
  });
}

function LandDialog(props: { app: AppContext; target: LandTarget; close: () => void }) {
  const projects = props.app.services.projects;
  const submit = useSubmission();
  const [overrides, setOverrides] = createSignal<LandOverrides>(NO_OVERRIDES);
  const [keep, setKeep] = createSignal(false);
  const [reply, setReply] = createSignal<LandReply>();
  const [showOutcome, setShowOutcome] = createSignal(false);
  const [reason, setReason] = createSignal("");
  const checking = useSubmission();
  let poll: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(poll));

  const run = (dryRun: boolean) =>
    void submit.run(
      () => projects.land(props.target.project, props.target.id, landOptions(dryRun, keep(), overrides(), reason())),
      (result) => {
        setReply(result);
        setOverrides((current) => reconcileOverrides(result, current));
        setShowOutcome(isLandOutcome(result, dryRun));
      },
    );
  onSettled(() => run(true));
  // Start the needed checks, read their runs until they end, then judge the tree again.
  const runChecks = () =>
    void checking.run(
      async () => {
        const { project, id } = props.target;
        const started = await projects.startChecks(project, id);
        const ids = started.runs.map((run) => run.id);
        while (!runsEnded(await projects.checkRuns(project, id), ids)) {
          await new Promise((resolve) => {
            poll = setTimeout(resolve, RUN_POLL_MS);
          });
        }
      },
      () => run(true),
    );
  const toggle = (key: keyof LandOverrides, value: boolean) => {
    setOverrides({ ...overrides(), [key]: value });
    onSettled(() => run(true));
  };

  return (
    <div class="land-dialog" aria-busy={submit.busy() ? "true" : "false"}>
      <Show when={reply()}>
        {(current) => (
          <>
            <Show when={current().commits.length}>
              <section aria-label="Commits">
                <div class="land-range mono">{rangeLabel(current())}</div>
                <ul class="land-commits">
                  <For each={current().commits}>
                    {(commit) => (
                      <li>
                        <span class="mono">{short(commit.sha)}</span> {commit.subject}
                        <Show when={commit.signed}>
                          <span class="land-signed" title="Has a signature">
                            {" "}
                            signed
                          </span>
                        </Show>
                      </li>
                    )}
                  </For>
                </ul>
              </section>
            </Show>
            <Show when={!showOutcome() && current().blockers.length}>
              <section aria-label="Blockers">
                <h4>Blocked</h4>
                <ul class="land-blockers">
                  <For each={blockerViews(current())}>
                    {(blocker) => (
                      <li>
                        <div>{blocker.message}</div>
                        <Show when={blocker.fix}>
                          <div class="browse-secondary">{blocker.fix}</div>
                        </Show>
                        <Show when={blocker.override}>
                          {(override) => (
                            <Checkbox
                              checked={() => overrides()[override().key]}
                              label={override().label}
                              disabled={submit.busy()}
                              onChange={(value) => toggle(override().key, value)}
                            />
                          )}
                        </Show>
                      </li>
                    )}
                  </For>
                </ul>
              </section>
            </Show>
            <Show when={!showOutcome() && current().checks.length}>
              <section aria-label="Checks">
                <h4>Checks</h4>
                <table class="land-steps">
                  <tbody>
                    <For each={checkViews(current())}>
                      {(check) => (
                        <tr>
                          <td>{check.name}</td>
                          <td>{check.state}</td>
                          <td>
                            <Show when={check.run}>
                              <Button kind="plain" onClick={() => openCheckLog(props.app, check.name, check.run)}>
                                Log
                              </Button>
                            </Show>
                          </td>
                        </tr>
                      )}
                    </For>
                  </tbody>
                </table>
                <div class="browse-toolbar">
                  <Button disabled={checking.busy() || submit.busy()} onClick={runChecks}>
                    Run checks
                  </Button>
                  <Status busy={checking.busy()} error={checking.error()} />
                </div>
              </section>
            </Show>
            <Show when={!showOutcome() && overrides().skipChecks}>
              <Field label="Why land without passed checks (goes on the cards)">
                <TextInput value={reason()} onInput={setReason} />
              </Field>
            </Show>
            <section aria-label="Steps">
              <h4>{showOutcome() ? outcome(current()) : "Steps"}</h4>
              <table class="land-steps">
                <tbody>
                  <For each={stepViews(current().steps)}>
                    {(step) => (
                      <>
                        <tr class={`land-step-${step.state}`}>
                          <td>{step.name}</td>
                          <td>{step.state}</td>
                          <td>{step.detail}</td>
                        </tr>
                        <Show when={step.calls.length}>
                          <tr>
                            <td colspan={3}>
                              <pre class="land-calls mono">{step.calls.join("\n")}</pre>
                            </td>
                          </tr>
                        </Show>
                      </>
                    )}
                  </For>
                </tbody>
              </table>
            </section>
          </>
        )}
      </Show>
      <Show when={!showOutcome()}>
        <Checkbox
          checked={keep}
          label="Keep the worktree and its branch"
          disabled={submit.busy()}
          onChange={(value) => {
            setKeep(value);
            onSettled(() => run(true));
          }}
        />
        <p class="browse-secondary">If the demo VM runs this worktree, switch it first.</p>
      </Show>
      <div role="status">
        <Status busy={submit.busy()} error={submit.error()} />
      </div>
      <footer class="dialog-actions">
        <Button onClick={props.close} disabled={submit.busy()}>
          {showOutcome() ? "Close" : "Cancel"}
        </Button>
        <Show when={!showOutcome() && reply()?.blockers.length}>
          <Button disabled={submit.busy() || checking.busy()} onClick={() => run(true)}>
            Refresh plan
          </Button>
        </Show>
        <Show
          when={showOutcome()}
          fallback={
            <Button
              kind="primary"
              disabled={submit.busy() || checking.busy() || !canLand(reply(), overrides(), reason())}
              onClick={() => run(false)}
            >
              Land
            </Button>
          }
        >
          <Show when={reply()?.steps.some((step) => step.state === "failed")}>
            <Button kind="primary" disabled={submit.busy()} onClick={() => run(false)}>
              Land again
            </Button>
          </Show>
        </Show>
      </footer>
    </div>
  );
}

function openCheckLog(app: AppContext, name: string, id: string): void {
  openDialog(`Check ${name}`, () => <CheckLogView app={app} id={id} />, { wide: true, resizable: true });
}

function CheckLogView(props: { app: AppContext; id: string }) {
  const read = useSubmission();
  const [text, setText] = createSignal("");
  onSettled(
    () =>
      void read.run(
        () => props.app.services.projects.checkLog(props.id),
        (log) => setText(log.truncated ? `(earlier output left out)\n${log.text}` : log.text),
      ),
  );
  return (
    <div class="land-dialog">
      <Status busy={read.busy()} error={read.error()} />
      <pre class="land-calls mono">{text()}</pre>
    </div>
  );
}
