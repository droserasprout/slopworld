//! Start a flow, or try it: a dialog built from its typed inputs (`startInputs.ts` maps them).
//! Start posts `flow_start`; a start refused because a run with the same key value is live
//! names that run with a link to it. Try posts `flow_dry_run`, optionally with a recorded event
//! as the trigger (inputs the event provides may then be left empty), and shows the planned
//! calls; nothing acts.

import { createMemo, createSignal, For, Match, onSettled, Show, Switch } from "solid-js";
import { currentApp } from "../../app/context";
import { LiveKeyRefusal } from "../../app/services/runs";
import type { FlowDryRunReply, FlowInput, FlowSummary } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Checkbox, Field, Status, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { Selector, type SelectorOption } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { openRun } from "../inbox/links";
import { CallRow } from "./RunView";
import {
  ATTACHED,
  attachedAgents,
  chosenCheckout,
  type Draft,
  declaredDefault,
  hasDefault,
  initialDraft,
  inputKind,
  prefillAttached,
  startInputs,
} from "./startInputs";

/** Open the Start dialog for a saved flow. */
export function startFlowDialog(summary: FlowSummary): void {
  openDialog(`Start ${summary.title || summary.name}`, (close) => (
    <StartForm close={close} summary={summary} mode="start" />
  ));
}

/** Try a saved flow on a recorded event or on inputs, with no side effects. */
export function tryFlowDialog(summary: FlowSummary): void {
  openDialog(
    `Try ${summary.title || summary.name}`,
    (close) => <StartForm close={close} summary={summary} mode="try" />,
    { wide: true },
  );
}

/** A recorded event as `OUTBOX:SEQ` (`board:42`), or null when the text is not one. */
export function parseEvent(text: string): { outbox: string; seq: bigint } | null {
  const match = /^\s*(board|workspace):(\d+)\s*$/.exec(text);
  return match ? { outbox: match[1]!, seq: BigInt(match[2]!) } : null;
}

function StartForm(props: { close: () => void; summary: FlowSummary; mode: "start" | "try" }) {
  const app = currentApp();
  const { runs, projects, boards } = app.services;
  const scopes = useValue(projects.scopes);
  const catalog = useValue(boards.catalog.value);
  const sessions = useValue(app.hub.sessions);
  const inputs = () => props.summary.inputs;
  const [draft, setDraft] = createSignal<Draft>(initialDraft(props.summary.inputs));
  const [problems, setProblems] = createSignal<Readonly<Record<string, string>>>({});
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [refusal, setRefusal] = createSignal<LiveKeyRefusal | null>(null);
  const [event, setEvent] = createSignal("");
  const [eventProblem, setEventProblem] = createSignal<string | null>(null);
  const [transcript, setTranscript] = createSignal<FlowDryRunReply | null>(null);
  let disposed = false;
  onSettled(() => {
    const releaseBoards = boards.catalog.retain();
    return () => {
      disposed = true;
      releaseBoards();
    };
  });

  // Inputs the user set: a dry run on an event leaves the others to the event.
  const touched = new Set<string>();
  const set = (name: string, value: string | boolean) => {
    touched.add(name);
    // Choosing a worktree refills agent inputs that default to its attached agent, unless the user
    // picked one.
    setDraft((current) =>
      prefillAttached(inputs(), { ...current, [name]: value }, sessions(), touched, projectName()),
    );
    setProblems((current) => {
      const next = { ...current };
      delete next[name];
      return next;
    });
  };

  // Sessions name their project by name; the flow names it by ID.
  const projectName = createMemo(
    () => scopes().find((scope) => scope.projectId === props.summary.project)?.project ?? "",
  );
  const worktreeOptions = createMemo((): SelectorOption<string>[] =>
    scopes()
      .filter((scope) => scope.projectId === props.summary.project)
      .map((scope) => ({ value: scope.worktree, label: scope.name, tip: scope.branch })),
  );
  const agentOptions = createMemo((): SelectorOption<string>[] => {
    const attached = new Set(
      attachedAgents(sessions(), chosenCheckout(inputs(), draft(), projectName())).map(({ name }) => name),
    );
    return sessions()
      .filter((session) => !session.host && !session.ephemeral && (session.launch?.agent || session.worker?.enabled))
      .sort((a, b) => Number(attached.has(b.name)) - Number(attached.has(a.name)) || a.name.localeCompare(b.name))
      .map((session) => ({
        value: session.name,
        label: attached.has(session.name) ? `${session.name} (attached)` : session.name,
      }));
  });
  const cardOptions = createMemo((): SelectorOption<string>[] =>
    (catalog()?.boards ?? []).flatMap((board) =>
      board.columns.flatMap((column) =>
        column.cards
          .filter((card) => card.key)
          .map((card) => ({ value: card.key, label: `${card.key} ${card.title}`, tip: column.name })),
      ),
    ),
  );

  const trial = () => {
    const text = event().trim();
    const recorded = text ? parseEvent(text) : null;
    if (text && !recorded) {
      setEventProblem("Name a recorded event as board:SEQ or workspace:SEQ.");
      return;
    }
    // With an event, inputs it carries may be left empty: send only what was filled in or set,
    // but still refuse what was typed wrong.
    const mapping = startInputs(inputs(), draft(), recorded ? touched : undefined);
    const problems = mapping.problems;
    setProblems(problems);
    if (Object.keys(problems).length) return;
    setBusy(true);
    setError(null);
    void runs
      .dryRun(props.summary.project, props.summary.name, { ...recorded, inputs: mapping.inputs })
      .then(
        (reply) => {
          if (!disposed) setTranscript(reply);
        },
        (failure: unknown) => {
          if (!disposed) setError(describeError(failure));
        },
      )
      .finally(() => {
        if (!disposed) setBusy(false);
      });
  };

  const submit = () => {
    if (busy()) return;
    if (props.mode === "try") {
      trial();
      return;
    }
    const mapping = startInputs(inputs(), draft());
    setProblems(mapping.problems);
    if (Object.keys(mapping.problems).length) return;
    setBusy(true);
    setError(null);
    setRefusal(null);
    void runs
      .start(props.summary.project, props.summary.name, mapping.inputs, props.summary.key)
      .then(
        (run) => {
          if (disposed) return;
          props.close();
          openRun(app, run.id);
        },
        (failure: unknown) => {
          if (disposed) return;
          if (failure instanceof LiveKeyRefusal) setRefusal(failure);
          else setError(describeError(failure));
        },
      )
      .finally(() => {
        if (!disposed) setBusy(false);
      });
  };

  const hint = (input: FlowInput) => {
    const parts = [input.description];
    const fallback = declaredDefault(input);
    if (inputKind(input) === "agent" && fallback === ATTACHED)
      parts.push("Left empty: the agent attached to the worktree.");
    else if (hasDefault(input) && inputKind(input) !== "bool")
      parts.push(`Left empty: ${JSON.stringify(fallback ?? input.defaultJson)}.`);
    if (props.summary.key === input.name) parts.push("The key: one live run per value.");
    return parts.filter(Boolean).join(" ");
  };

  return (
    <form
      class="flows-new flow-start"
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      <Show when={props.mode === "try"}>
        <p class="flows-dim">
          A dry run plans the calls without making them, up to the first wait. Name a recorded event to replay it as the
          trigger, or leave it empty and give inputs.
        </p>
        <Field
          label="Event"
          hint="board:SEQ or workspace:SEQ, as slopctl prints it; empty for none."
          error={eventProblem()}
        >
          <TextInput
            initial=""
            placeholder="board:42"
            monospace
            onInput={(text) => {
              setEvent(text);
              setEventProblem(null);
            }}
          />
        </Field>
      </Show>
      <Show when={!inputs().length}>
        <p class="flows-dim">This flow takes no inputs.</p>
      </Show>
      <For each={inputs()} keyed={(input) => input.name}>
        {(input) => (
          <Field label={input().name} hint={hint(input())} error={problems()[input().name]}>
            <Switch
              fallback={
                <TextInput
                  initial={String(draft()[input().name] ?? "")}
                  type={inputKind(input()) === "int" ? "number" : "text"}
                  onInput={(text) => set(input().name, text)}
                />
              }
            >
              <Match when={inputKind(input()) === "bool"}>
                <Checkbox
                  checked={() => draft()[input().name] === true}
                  label={input().name}
                  bare
                  onChange={(value) => set(input().name, value)}
                />
              </Match>
              <Match when={inputKind(input()) === "worktree"}>
                <Selector
                  value={() => String(draft()[input().name] ?? "")}
                  options={worktreeOptions()}
                  placeholder="Pick a worktree"
                  label={input().name}
                  onChange={(value) => set(input().name, value)}
                />
              </Match>
              <Match when={inputKind(input()) === "agent"}>
                <Selector
                  value={() => String(draft()[input().name] ?? "")}
                  options={agentOptions()}
                  placeholder={hasDefault(input()) ? "Default" : "Pick an agent"}
                  label={input().name}
                  onChange={(value) => set(input().name, value)}
                />
              </Match>
              <Match when={inputKind(input()) === "card"}>
                <Selector
                  value={() => String(draft()[input().name] ?? "")}
                  options={cardOptions()}
                  placeholder="Pick a card"
                  label={input().name}
                  onChange={(value) => set(input().name, value)}
                />
              </Match>
              <Match when={inputKind(input()) === "choice"}>
                <Selector
                  value={() => String(draft()[input().name] ?? "")}
                  options={input().choices.map((choice) => ({ value: choice, label: choice }))}
                  placeholder={hasDefault(input()) ? "Default" : "Pick one"}
                  label={input().name}
                  onChange={(value) => set(input().name, value)}
                />
              </Match>
            </Switch>
          </Field>
        )}
      </For>
      <Show when={refusal()}>
        {(refused) => (
          <div class="status-line error" role="alert">
            {refused().message}
            <Show when={refused().run}>
              {(live) => (
                <>
                  {" "}
                  <Button
                    onClick={() => {
                      props.close();
                      openRun(app, live().id);
                    }}
                  >
                    Open run {live().id}
                  </Button>
                </>
              )}
            </Show>
          </div>
        )}
      </Show>
      <Show when={transcript()}>{(reply) => <DryRunTranscript reply={reply()} project={props.summary.project} />}</Show>
      <div role="status">
        <Status busy={busy()} error={error()} />
      </div>
      <footer class="dialog-actions">
        <Button onClick={props.close} disabled={busy()}>
          {transcript() ? "Close" : "Cancel"}
        </Button>
        <Button type="submit" kind="primary" disabled={busy()}>
          {props.mode === "try" ? (transcript() ? "Try again" : "Try") : "Start"}
        </Button>
      </footer>
    </form>
  );
}

/** A dry run's planned calls, how it ended, and what it printed. */
function DryRunTranscript(props: { reply: FlowDryRunReply; project?: string }) {
  const outcome = () =>
    props.reply.outcome === "waiting"
      ? "Stopped at the first wait."
      : props.reply.outcome === "done"
        ? "Finished."
        : props.reply.outcome === "failed"
          ? "Failed."
          : props.reply.outcome;
  return (
    <section class="run-section flow-transcript" aria-label="Planned calls">
      <h2>
        Planned calls <span class="flows-dim">{outcome()}</span>
      </h2>
      <Show when={props.reply.error}>
        <div class="status-line error">{props.reply.error}</div>
      </Show>
      <Show when={props.reply.calls.length} fallback={<p class="flows-dim">No calls.</p>}>
        <ol class="run-timeline">
          <For each={props.reply.calls} keyed={(call) => call.idx}>
            {(call) => <CallRow call={call()} project={props.project} />}
          </For>
        </ol>
      </Show>
      <Show when={props.reply.log.length}>
        <pre class="run-log">{props.reply.log.join("\n")}</pre>
      </Show>
    </section>
  );
}
