//! Message list shared by the task reader and board card feeds: a sender
//! face (the host keeps its icon), `prefix · sender · age` with the exact time on
//! hover, and selectable text (Markdown for board comments). Agent senders open their terminal on click.

import type { JSX } from "@solidjs/web";
import { For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { formatLocal } from "../../platform/locale";
import { useValue } from "../../ui/reactive";
import { openTerminal } from "../agents/sessionUi";
import { MarkdownText } from "../markdown/MarkdownText";
import { type FeedMessage, relativeTime, senderLabel } from "./feed";
import "./tasks.css";
import { AgentFace } from "../../ui/faces/AgentFace";
import { faceSeed } from "../../ui/faces/face";
import { HostFace } from "../../ui/faces/HostFace";
import { Icon } from "../../ui/kit/Icon";

export interface ConversationEntry {
  readonly key: string;
  readonly message: FeedMessage;
  /** Opens this entry's ⋯ menu; absent when the entry has none. */
  readonly menu?: (anchor: HTMLElement) => void;
  /** The body is Markdown (board comments); otherwise it shows as typed. */
  readonly markdown?: boolean;
}

function prefix(status: string | null): string {
  return status === null ? "Message from " : status === "" ? "" : `${status}  ·  `;
}

export function ConversationFeed(props: { entries: readonly ConversationEntry[]; now: number }): JSX.Element {
  const app = useApp();
  const layers = useValue(app.services.preferences.layers);
  const sessions = useValue(app.hub.sessions);
  const isAgent = (sender: string) => !!sender && sender !== "host" && sessions().some(({ name }) => name === sender);
  const exact = (timeMs: number) => (timeMs <= 0 ? "unknown time" : formatLocal(new Date(timeMs), layers().device));
  return (
    <ol class="conversation" aria-label="Messages">
      <For each={props.entries} keyed={(entry) => entry.key}>
        {(entry) => {
          const message = () => entry().message;
          const agent = () => isAgent(message().sender);
          const open = () => {
            if (agent()) openTerminal(app, message().sender);
          };
          return (
            <li class="conversation-message">
              <button
                type="button"
                class={["conversation-avatar", { host: message().sender === "host" }]}
                disabled={!agent()}
                onClick={open}
                title={
                  agent()
                    ? `Message from ${senderLabel(message().sender)}\nClick to open this agent's terminal.`
                    : `Message from ${senderLabel(message().sender)}`
                }
              >
                {message().sender === "host" ? (
                  <HostFace fallback={<Icon slot="home" />} />
                ) : message().sender ? (
                  <AgentFace seed={faceSeed(sessions(), message().sender)} />
                ) : (
                  "?"
                )}
              </button>
              <div class="conversation-card">
                <header class="conversation-header">
                  <span>{prefix(message().status)}</span>
                  <Show when={agent()} fallback={<span>{senderLabel(message().sender)}</span>}>
                    <button
                      type="button"
                      class="conversation-sender"
                      title={`Click to open ${message().sender}'s terminal.`}
                      onClick={open}
                    >
                      {message().sender}
                    </button>
                  </Show>
                  <Show when={message().timeMs > 0}>
                    <span title={exact(message().timeMs)}>{`  ·  ${relativeTime(message().timeMs, props.now)}`}</span>
                  </Show>
                  <Show when={entry().menu}>
                    {(menu) => (
                      <button
                        type="button"
                        class="conversation-menu"
                        aria-label="Message actions"
                        aria-haspopup="menu"
                        onClick={(event) => menu()(event.currentTarget)}
                      >
                        ···
                      </button>
                    )}
                  </Show>
                </header>
                <Show when={message().body}>
                  <Show when={entry().markdown} fallback={<p class="conversation-body">{message().body}</p>}>
                    <MarkdownText class="conversation-body markdown" text={message().body} />
                  </Show>
                </Show>
              </div>
            </li>
          );
        }}
      </For>
    </ol>
  );
}
