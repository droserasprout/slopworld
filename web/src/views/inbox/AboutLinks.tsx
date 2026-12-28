//! What an Inbox item is about: a decision's links, or a flow notice's.

import { For, Show } from "solid-js";
import { useApp } from "../../app/context";
import type { FlowLink } from "../../protocol/gen/slopworld_pb";
import { linkOpens, openFlowLink } from "./links";

export function AboutLinks(props: { links: readonly FlowLink[]; project: string }) {
  const app = useApp();
  return (
    <Show when={props.links.length}>
      <ul class="inbox-links" aria-label="About">
        <For each={props.links} keyed={(link) => `${link.kind}:${link.id}`}>
          {(link) => (
            <li>
              {/* The daemon found nothing by that ID in the project when it left the label out. */}
              <Show
                when={link().label && linkOpens(link())}
                fallback={
                  <span class="inbox-link" title={`${link().kind} ${link().id}`}>
                    {link().kind}: {link().label || link().id}
                  </span>
                }
              >
                <button type="button" class="inbox-link" onClick={() => openFlowLink(app, link(), props.project)}>
                  {link().kind}: {link().label || link().id}
                </button>
              </Show>
            </li>
          )}
        </For>
      </ul>
    </Show>
  );
}
