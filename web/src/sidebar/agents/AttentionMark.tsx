//! A session row's attention mark: its pending notifications, else a terminal bell the
//! daemon latched while notifications for it are off.

import { Show } from "solid-js";
import { useApp } from "../../app/context";
import { isFailure } from "../../app/services/notifications";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import { Icon } from "../../ui/kit/Icon";
import { useValue } from "../../ui/reactive";

export function AttentionMark(props: { session: SessionView }) {
  const app = useApp();
  const pending = useValue(app.services.notifications.pending);
  const own = () => pending().filter((notification) => notification.session === props.session.name);
  const failed = () => own().some((notification) => isFailure(notification.kind));
  const label = () => {
    const titles = own().map((notification) => notification.title);
    if (titles.length) return titles.join("\n");
    return props.session.runtime?.bell ? "Terminal bell" : "";
  };
  return (
    <Show when={label()}>
      <span class={["agent-attention", { failed: failed() }]} title={label()} role="img" aria-label={label()}>
        <Icon slot={failed() ? "cross" : "bell"} />
      </span>
    </Show>
  );
}
