//! The Queue's header: what waits for the user, or the tasks agents work on.

import type { JSX } from "@solidjs/web";
import { useApp } from "../../app/context";
import { useValue } from "../../ui/reactive";

export function QueueHead(props: { page: "inbox" | "tasks"; children?: JSX.Element }) {
  const app = useApp();
  const count = useValue(app.services.inbox.count);
  const page = (view: "inbox" | "tasks", label: () => string) => (
    <button
      type="button"
      class={["screen-tab", { active: props.page === view }]}
      aria-current={props.page === view ? "page" : undefined}
      onClick={() => app.workspace.open(view, {}, { reuseBy: [] })}
    >
      {label()}
    </button>
  );
  return (
    <header class="screen-head">
      <h1>Queue</h1>
      <nav class="screen-tabs" aria-label="Queue pages">
        {page("inbox", () => (count() ? `Waiting for you ${count()}` : "Waiting for you"))}
        {page("tasks", () => "Tasks")}
      </nav>
      <span class="screen-head-actions">{props.children}</span>
    </header>
  );
}
