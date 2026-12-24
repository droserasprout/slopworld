//! One journaled call of a run, a test or a dry run: a line saying what it did (`callText.ts`),
//! and on demand its links, source line, arguments and result as recorded.

import { For, Show } from "solid-js";
import type { FlowCallView } from "../../protocol/gen/slopworld_pb";
import { useMinuteClock } from "../../ui/clock";
import { Icon } from "../../ui/kit/Icon";
import { callText } from "./callText";
import { LinkChip } from "./LinkChip";
import { callDuration, prettyJson } from "./runText";

export function CallRow(props: { call: FlowCallView; project?: string }) {
  // A running call's duration grows on the shared clock.
  const now = useMinuteClock();
  const described = () => callText(props.call);
  /** What the line itself does not say: finished is the normal case. */
  const state = () =>
    props.call.state === "finished" ? "" : props.call.state === "started" ? "now" : props.call.state;
  return (
    <li class={["run-call", `state-${props.call.state}`, `tone-${described().tone}`]}>
      <details>
        <summary>
          <span class="run-call-mark" aria-hidden="true" />
          <span class="run-call-text">{described().text}</span>
          <Show when={state()}>
            <span class="run-call-state">{state()}</span>
          </Show>
          <span class="run-call-time">{callDuration(props.call, now())}</span>
          <span class="run-call-fold">
            <Icon slot="chevron_right" />
          </span>
        </summary>
        <div class="run-call-body">
          <div class="run-links">
            <code>{props.call.name}</code>
            <span class="flows-dim">
              call {props.call.idx}
              <Show when={props.call.line}>
                , {props.call.path} line {props.call.line}
              </Show>
            </span>
            <For each={props.call.links}>{(link) => <LinkChip link={link} project={props.project} />}</For>
          </div>
          <Show when={props.call.argsJson && props.call.argsJson !== "{}"}>
            <span class="flows-dim">Arguments</span>
            <pre class="run-json">{prettyJson(props.call.argsJson)}</pre>
          </Show>
          <Show when={props.call.outcomeJson}>
            <span class="flows-dim">{props.call.error ? "Error" : "Result"}</span>
            <pre class={["run-json", { failed: props.call.error }]}>{prettyJson(props.call.outcomeJson)}</pre>
          </Show>
        </div>
      </details>
    </li>
  );
}
