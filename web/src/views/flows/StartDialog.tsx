//! Start a flow, or try it: a dialog built from its typed inputs (`startInputs.ts` maps them).
//! Start posts `flow_start`; a start refused because a run with the same key value is live
//! names that run with a link to it. A worktree input may name a new worktree: Start creates it
//! first and then holds its ID, so a refused start does not create another. Try posts
//! `flow_dry_run`, optionally with a recorded event as the trigger, and shows the planned calls;
//! nothing acts. `dryRun.ts` owns what a Try sends (the inputs as for Start, event or not) and
//! which transcript still shows.

import { createMemo, createSignal, For, Match, onSettled, Show, Switch } from "solid-js";
import { currentApp } from "../../app/context";
import { LiveKeyRefusal } from "../../app/services/runs";
import type { FlowDryRunReply, FlowSummary } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Checkbox, Field, Status, TextInput } from "../../ui/kit/Fields";
import { openDialog } from "../../ui/kit/overlay";
import { Selector, type SelectorOption } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { canCreateWorktree } from "../agents/forms";
import { openRun } from "../inbox/links";
import { CallRow } from "./CallRow";
import { DryRuns, dryRunRequest } from "./dryRun";
import {
  attachedAgents,
  chosenCheckout,
  type Draft,
  hasDefault,
  initialDraft,
  inputHint,
  inputKind,
  NEW_WORKTREE,
  newWorktreeInputs,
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

function StartForm(props: { close: () => void; summary: FlowSummary; mode: "start" | "try" }) {
  const app = currentApp();
  const { runs, projects, boards } = app.services;
  const scopes = useValue(projects.scopes);
  const entries = useValue(projects.catalog.value);
  const catalog = useValue(boards.catalog.value);
  const sessions = useValue(app.hub.sessions);
  const inputs = () => props.summary.inputs;
  const [draft, setDraft] = createSignal<Draft>(initialDraft(props.summary.inputs));
  // Name and base revision of the worktree each worktree input creates.
  const [newTrees, setNewTrees] = createSignal<Readonly<Record<string, { name?: string; base?: string }>>>({});
  const [problems, setProblems] = createSignal<Readonly<Record<string, string>>>({});
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [refusal, setRefusal] = createSignal<LiveKeyRefusal | null>(null);
  const [event, setEvent] = createSignal("");
  const [eventProblem, setEventProblem] = createSignal<string | null>(null);
  const tries = new DryRuns(app.hub);
  const transcript = useValue(tries.transcript);
  const tryError = useValue(tries.error);
  const trying = useValue(tries.busy);
  let disposed = false;
  onSettled(() => {
    const releaseBoards = boards.catalog.retain();
    return () => {
      disposed = true;
      tries.dispose();
      releaseBoards();
    };
  });

  // Inputs the user set: the attached-agent prefill leaves them alone.
  const touched = new Set<string>();
  const set = (name: string, value: string | boolean) => {
    touched.add(name);
    tries.edited();
    // Choosing a worktree refills agent inputs that default to its attached agent, unless the user
    // picked one.
    setDraft((current) => prefillAttached(inputs(), { ...current, [name]: value }, sessions(), touched, projectName()));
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
  // Flows refuse the main checkout as a worktree. A Try changes nothing, so it creates none.
  const worktreeOptions = createMemo((): SelectorOption<string>[] => {
    const trees = scopes()
      .filter((scope) => scope.projectId === props.summary.project && scope.worktree !== "main")
      .map((scope) => ({ value: scope.worktree, label: scope.name, tip: scope.branch }));
    if (props.mode === "try") return trees;
    const entry = entries()?.find(({ project }) => project.id === props.summary.project);
    const creatable = canCreateWorktree(entry?.worktrees ?? []);
    return [
      ...trees,
      {
        value: NEW_WORKTREE,
        label: "Create a worktree",
        disabled: !creatable,
        tip: creatable ? undefined : "This project has no Git commit to start a worktree from.",
      },
    ];
  });
  const setNewTree = (input: string, field: "name" | "base", text: string) =>
    setNewTrees((current) => ({ ...current, [input]: { ...current[input], [field]: text } }));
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
    const mapping = dryRunRequest(inputs(), draft(), event());
    setEventProblem(mapping.eventProblem);
    setProblems(mapping.problems);
    const body = mapping.body;
    if (!body) return;
    tries.run(() => runs.dryRun(props.summary.project, props.summary.name, body));
  };

  const submit = () => {
    if (busy() || trying()) return;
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
    const start = async () => {
      const values = { ...mapping.inputs };
      for (const input of newWorktreeInputs(inputs(), draft())) {
        const { name, base } = newTrees()[input] ?? {};
        const tree = await projects.saveWorktree({
          project: projectName(),
          name: name?.trim() || undefined,
          baseName: props.summary.name,
          base: base?.trim() || undefined,
        });
        values[input] = tree.id;
        if (!disposed) set(input, tree.id);
      }
      return runs.start(props.summary.project, props.summary.name, values, props.summary.key);
    };
    void start()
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
          trigger, or leave it empty; the inputs are given as for Start either way.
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
              tries.edited();
            }}
          />
        </Field>
      </Show>
      <Show when={!inputs().length}>
        <p class="flows-dim">This flow takes no inputs.</p>
      </Show>
      <For each={inputs()} keyed={(input) => input.name}>
        {(input) => (
          <>
            <Field
              label={input().name}
              hint={inputHint(input(), props.summary.key === input().name)}
              error={problems()[input().name]}
            >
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
            <Show when={inputKind(input()) === "worktree" && draft()[input().name] === NEW_WORKTREE}>
              <Field
                label="Worktree name (optional)"
                hint={`Left empty: ${props.summary.name}, numbered when that is taken.`}
              >
                <TextInput
                  initial={newTrees()[input().name]?.name ?? ""}
                  onInput={(text) => setNewTree(input().name, "name", text)}
                />
              </Field>
              <Field label="Base revision" hint="Left empty: the main checkout's HEAD. Uncommitted changes stay there.">
                <TextInput
                  initial={newTrees()[input().name]?.base ?? ""}
                  monospace
                  onInput={(text) => setNewTree(input().name, "base", text)}
                />
              </Field>
            </Show>
          </>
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
        <Status busy={busy() || trying()} error={error() ?? tryError()} />
      </div>
      <footer class="dialog-actions">
        <Button onClick={props.close} disabled={busy()}>
          {transcript() ? "Close" : "Cancel"}
        </Button>
        <Button type="submit" kind="primary" disabled={busy() || trying()}>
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
