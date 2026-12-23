//! A link of a run or a call as a chip; a kind this client can open is a button.

import { Show } from "solid-js";
import { useApp } from "../../app/context";
import type { FlowLink } from "../../protocol/gen/slopworld_pb";
import { linkOpens, openFlowLink } from "../inbox/links";

export function LinkChip(props: { link: FlowLink; project?: string }) {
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
