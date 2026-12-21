//! The top bar's Flows entry with the count of runs waiting for a decision. It follows the flow
//! list for the app's life, so the count is current before Flows is opened.

import { createMemo, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { FlowsReply } from "../../protocol/gen/slopworld_pb";
import { Icon } from "../../ui/kit/Icon";
import { useValue } from "../../ui/reactive";
import "../inbox/inbox.css";

/** Runs parked on a decision, over every listed flow. */
export function runsNeedingYou(reply: FlowsReply | null): number {
  return (reply?.flows ?? []).reduce((sum, flow) => sum + flow.needsYou, 0);
}

export function FlowsButton(props: { keys: string }) {
  const app = useApp();
  const list = useValue(app.services.flows.list.value);
  onSettled(() => app.services.flows.watch());
  const count = createMemo(() => runsNeedingYou(list()));
  const label = () => (count() ? `Flows: ${count() === 1 ? "1 run needs" : `${count()} runs need`} you` : "Flows");
  return (
    <button
      type="button"
      class="topbar-button inbox-button"
      aria-label={label()}
      title={`${label()}${props.keys}`}
      onClick={() => app.commands.run("flows.toggle")}
    >
      <Icon slot="flows" />
      <Show when={count()}>
        <span class="inbox-badge" aria-hidden="true">
          {count() > 99 ? "99+" : count()}
        </span>
      </Show>
    </button>
  );
}
