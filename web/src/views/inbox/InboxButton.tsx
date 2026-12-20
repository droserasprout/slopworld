//! The top bar's Inbox entry with the count of open decisions and alerts. It follows the Inbox
//! for the app's life, so the count is current before the Inbox is opened.

import { onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { Icon } from "../../ui/kit/Icon";
import { useValue } from "../../ui/reactive";
import "./inbox.css";

export function InboxButton(props: { keys: string }) {
  const app = useApp();
  const count = useValue(app.services.inbox.count);
  onSettled(() => app.services.inbox.retain());
  const label = () => (count() ? `Inbox: ${count()} waiting` : "Inbox");
  return (
    <button
      type="button"
      class="topbar-button inbox-button"
      aria-label={label()}
      title={`${label()}${props.keys}`}
      onClick={() => app.commands.run("inbox.toggle")}
    >
      <Icon slot="inbox" />
      <Show when={count()}>
        <span class="inbox-badge" aria-hidden="true">
          {count() > 99 ? "99+" : count()}
        </span>
      </Show>
    </button>
  );
}
