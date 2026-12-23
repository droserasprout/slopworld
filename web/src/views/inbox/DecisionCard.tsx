//! One decision: its question, items, links and earlier answers, and the choices that answer it.
//! The Inbox lists these; a run's page shows the one it waits on. `InboxService` sends answers
//! and keeps refused ones (`RefusalNote`).

import { createEffect, createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import {
  AnswerRefused,
  answerProblem,
  commentRule,
  type ItemState,
  type ItemStates,
  itemState,
  type Refusal,
} from "../../app/services/inbox";
import { agoText, compactAge } from "../../app/services/tasks";
import type { Decision, DecisionAnswer } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Status, TextArea } from "../../ui/kit/Fields";
import { showNotice } from "../../ui/kit/notice";
import { MarkdownText } from "../markdown/MarkdownText";
import { decisionLinks, linkOpens, openFlowLink } from "./links";
import "./inbox.css";

/** A run asker (`flow:NAME#RUN`) reads as the flow; agents and the host as themselves. */
export function askerLabel(asker: string): string {
  const run = /^flow:([^#]+)#(.+)$/.exec(asker);
  if (run) return `flow ${run[1]}`;
  return asker === "host" ? "you" : asker;
}

/** The "All" box above more rows than this. */
const ALL_TOGGLE_ABOVE = 3;

function choiceLabel(decision: Decision, key: string): string {
  return decision.choices.find((each) => each.key === key)?.label || key;
}

/** What the deadline does: when, and which choice it picks. */
export function deadlineLabel(decision: Decision, nowMs = Date.now()): string | null {
  if (decision.deadlineMs === undefined) return null;
  const left = Number(decision.deadlineMs) - nowMs;
  if (!decision.defaultChoice) {
    if (left <= 0) return "Deadline passed without an answer.";
    return `The run will time out in ${compactAge(nowMs - left, nowMs)} without an answer.`;
  }
  const fallback = choiceLabel(decision, decision.defaultChoice);
  if (left <= 0) return `Deadline passed: ${fallback} applies.`;
  return `Unanswered in ${compactAge(nowMs - left, nowMs)}, ${fallback} applies.`;
}

export function RefusalNote(props: { refusal: Refusal }) {
  const answer = () => props.refusal.decision?.answer;
  return (
    <div class="inbox-refusal" role="alert">
      <strong>Your answer was not recorded: the first answer wins.</strong>
      <Show when={props.refusal.decision}>
        {(decision) => (
          <span>
            {decision().title}:{" "}
            <Show when={answer()} fallback={`now ${decision().state}.`}>
              {(kept) => (
                <>
                  answered {choiceLabel(decision(), kept().choice) || "with a comment"}
                  {kept().by === "deadline" ? " by its deadline" : ` by ${askerLabel(kept().by)}`},{" "}
                  {agoText(kept().atMs)}.
                  <Show when={kept().comment}>
                    <q>{kept().comment}</q>
                  </Show>
                </>
              )}
            </Show>
          </span>
        )}
      </Show>
      <Show when={!props.refusal.decision}>
        <span>{props.refusal.message}</span>
      </Show>
    </div>
  );
}

/** One decision with everything needed to answer it, in the Inbox and on its run's page. */
export function DecisionCard(props: { decision: Decision; highlighted?: boolean; refusal?: Refusal | undefined }) {
  const app = useApp();
  const [comment, setComment] = createSignal("");
  const [problem, setProblem] = createSignal<string | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [now, setNow] = createSignal(Date.now());
  const [items, setItems] = createSignal<ItemStates>(new Map());
  let field: HTMLDivElement | undefined;
  let rows: HTMLDivElement | undefined;

  // The deadline line counts down while shown.
  onSettled(() => {
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(timer);
  });

  const open = () => !props.decision.choices.length;
  const links = createMemo(() => decisionLinks(props.decision));
  const commenting = () => open() || props.decision.choices.some((each) => each.comment !== "none" && each.comment);

  async function answer(choice: string): Promise<void> {
    if (busy()) return;
    const text = comment();
    const blocked = answerProblem(props.decision, choice, text, items());
    setProblem(blocked);
    if (blocked) {
      // The comment's problem comes first; else a ticked row's missing text.
      const area = answerProblem(props.decision, choice, text) ? field : rows;
      (
        area?.querySelector<HTMLTextAreaElement>("textarea[aria-invalid='true']") ?? area?.querySelector("textarea")
      )?.focus();
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await app.services.inbox.answer(props.decision, choice, text, items());
      const label = choice ? choiceLabel(props.decision, choice) : "your answer";
      showNotice(`${props.decision.title}: ${label}`, "success");
    } catch (failure) {
      // A refusal shows from the service's list (`refusals`).
      if (!(failure instanceof AnswerRefused)) setError(describeError(failure));
    } finally {
      setBusy(false);
    }
  }

  return (
    <article class={["inbox-card", { highlighted: props.highlighted }]} data-decision={props.decision.id}>
      <header class="inbox-card-header">
        <h3>{props.decision.title}</h3>
        <span class="inbox-dim">
          {askerLabel(props.decision.asker)} · {agoText(props.decision.createdMs, now())}
        </span>
      </header>
      <Show when={props.refusal}>{(refusal) => <RefusalNote refusal={refusal()} />}</Show>
      <Show when={props.decision.body}>
        <MarkdownText class="inbox-body" text={props.decision.body} />
      </Show>
      <Show when={props.decision.items.length}>
        <div ref={rows}>
          <ItemRows
            decision={props.decision}
            items={items()}
            disabled={busy()}
            onChange={(next) => {
              setItems(next);
              setProblem(null);
            }}
          />
        </div>
      </Show>
      <Show when={links().length}>
        <ul class="inbox-links" aria-label="About">
          <For each={links()} keyed={(link) => `${link.kind}:${link.id}`}>
            {(link) => (
              <li>
                <Show
                  when={linkOpens(link())}
                  fallback={
                    <span class="inbox-link" title={`${link().kind} ${link().id}`}>
                      {link().kind}: {link().label || link().id}
                    </span>
                  }
                >
                  <button
                    type="button"
                    class="inbox-link"
                    onClick={() => openFlowLink(app, link(), props.decision.project)}
                  >
                    {link().kind}: {link().label || link().id}
                  </button>
                </Show>
              </li>
            )}
          </For>
        </ul>
      </Show>
      <Show when={props.decision.earlier.length}>
        <details class="inbox-earlier">
          <summary>
            {props.decision.earlier.length === 1
              ? "1 earlier answer"
              : `${props.decision.earlier.length} earlier answers`}
          </summary>
          <ol>
            <For each={props.decision.earlier} keyed={(earlier) => earlier.id}>
              {(earlier) => (
                <li>
                  <Show when={earlier().answer} fallback={earlier().state}>
                    {(kept) => (
                      <>
                        <strong>{choiceLabel(earlier(), kept().choice) || "answered"}</strong>
                        <Show when={kept().comment}>
                          {" "}
                          <q>{kept().comment}</q>
                        </Show>{" "}
                        <span class="inbox-dim">{agoText(kept().atMs, now())}</span>
                        <AnsweredItems decision={earlier()} answer={kept()} />
                      </>
                    )}
                  </Show>
                </li>
              )}
            </For>
          </ol>
        </details>
      </Show>
      <Show when={commenting()}>
        <div class="inbox-comment" ref={field}>
          <TextArea
            label={open() ? "Answer" : "Comment"}
            placeholder={
              open()
                ? "Your answer"
                : props.decision.choices.some((each) => each.comment === "required")
                  ? "Comment (some choices need one)"
                  : "Comment (optional)"
            }
            rows={3}
            value={comment()}
            onInput={(text) => {
              setComment(text);
              setProblem(null);
            }}
            onSubmit={() => open() && void answer("")}
          />
        </div>
      </Show>
      <div class="inbox-choices">
        <Show
          when={!open()}
          fallback={
            <Button kind="primary" disabled={busy()} onClick={() => void answer("")}>
              Send answer
            </Button>
          }
        >
          <For each={props.decision.choices} keyed={(choice) => choice.key}>
            {(choice) => (
              <button
                type="button"
                class={["btn", "inbox-choice", { default: props.decision.defaultChoice === choice().key }]}
                disabled={busy()}
                title={commentRule(props.decision, choice().key) === "required" ? "Needs a comment" : undefined}
                onClick={() => void answer(choice().key)}
              >
                {choice().label || choice().key}
                <Show when={choice().comment === "required"}>
                  <span class="inbox-dim"> · comment</span>
                </Show>
              </button>
            )}
          </For>
        </Show>
      </div>
      <Show when={deadlineLabel(props.decision, now())}>{(label) => <div class="inbox-deadline">{label()}</div>}</Show>
      <Status busy={busy()} error={problem() ?? error()} />
    </article>
  );
}

/**
 * A decision's items: a checkbox, the label in bold and the description muted, and a text
 * field that grows from one line unless the row takes no text. Above more than a few rows
 * an "All" box ticks or clears them all.
 */
function ItemRows(props: {
  decision: Decision;
  items: ItemStates;
  disabled: boolean;
  onChange: (items: ItemStates) => void;
}) {
  const states = () => props.decision.items.map((item) => itemState(item, props.items));
  const ticked = () => states().filter(({ checked }) => checked).length;
  const set = (key: string, change: Partial<ItemState>) => {
    const item = props.decision.items.find((each) => each.key === key);
    if (!item) return;
    props.onChange(new Map(props.items).set(key, { ...itemState(item, props.items), ...change }));
  };
  let allBox: HTMLInputElement | undefined;
  // Some rows ticked: the All box shows neither state.
  createEffect(
    () => [ticked(), props.decision.items.length] as const,
    ([count, total]) => {
      if (allBox) allBox.indeterminate = count > 0 && count < total;
    },
  );
  const setAll = (checked: boolean) => {
    const next = new Map(props.items);
    for (const item of props.decision.items) next.set(item.key, { ...itemState(item, props.items), checked });
    props.onChange(next);
  };

  return (
    <fieldset class="inbox-items" disabled={props.disabled}>
      <legend class="inbox-dim">
        {ticked()} of {props.decision.items.length} ticked
      </legend>
      <Show when={props.decision.items.length > ALL_TOGGLE_ABOVE}>
        <label class="checkbox inbox-items-all">
          <input
            type="checkbox"
            checked={ticked() === props.decision.items.length}
            ref={allBox}
            onChange={(event) => setAll(event.currentTarget.checked)}
          />
          <span>All</span>
        </label>
      </Show>
      <ul class="inbox-item-list">
        <For each={props.decision.items} keyed={(item) => item.key}>
          {(item) => {
            const state = () => itemState(item(), props.items);
            const required = () => item().input === "required";
            const missing = () => required() && state().checked && !state().text.trim();
            return (
              <li class={["inbox-item", { unchecked: !state().checked }]}>
                <label class="inbox-item-head">
                  <input
                    type="checkbox"
                    checked={state().checked}
                    onChange={(event) => set(item().key, { checked: event.currentTarget.checked })}
                  />
                  <span class="inbox-item-text">
                    <span>
                      <strong>{item().label || item().key}</strong>
                      <Show when={required()}>
                        <span class="inbox-dim"> · text required</span>
                      </Show>
                    </span>
                    <Show when={item().description}>
                      <span class="inbox-item-description">{item().description}</span>
                    </Show>
                  </span>
                </label>
                <Show when={item().input !== "none"}>
                  <textarea
                    class="input textarea inbox-item-field"
                    rows={1}
                    spellcheck={false}
                    aria-label={`${item().label || item().key}: text`}
                    aria-required={required() ? "true" : "false"}
                    aria-invalid={missing() ? "true" : "false"}
                    placeholder={required() ? "Required when ticked" : "Note (optional)"}
                    value={state().text}
                    onInput={(event) => {
                      grow(event.currentTarget);
                      set(item().key, { text: event.currentTarget.value });
                    }}
                  />
                </Show>
              </li>
            );
          }}
        </For>
      </ul>
    </fieldset>
  );
}

/** A one-line field grows with what is written in it. */
function grow(field: HTMLTextAreaElement): void {
  field.style.height = "auto";
  field.style.height = `${field.scrollHeight}px`;
}

/** How each item was answered: its tick, label and text. */
function AnsweredItems(props: { decision: Decision; answer: DecisionAnswer }) {
  const label = (key: string) => {
    const item = props.decision.items.find((each) => each.key === key);
    return item?.label || key;
  };
  return (
    <Show when={props.answer.items.length}>
      <ul class="inbox-item-answers">
        <For each={props.answer.items} keyed={(item) => item.key}>
          {(item) => (
            <li class={{ unchecked: !item().checked }}>
              <span class="inbox-item-tick" role="img" aria-label={item().checked ? "ticked" : "not ticked"}>
                {item().checked ? "☑" : "☐"}
              </span>{" "}
              {label(item().key)}
              <Show when={item().text}>
                {": "}
                <q>{item().text}</q>
              </Show>
            </li>
          )}
        </For>
      </ul>
    </Show>
  );
}
