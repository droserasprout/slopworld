//! Shared state badge for the Agents sidebar.

import { Show } from "solid-js";
import { type AgentState, visibleAgentState } from "../../app/services/sessions";
import type { SessionView } from "../../protocol/gen/slopworld_pb";
import "./agents.css";

const labels: Record<AgentState, string> = { down: "Down", idle: "Idle", working: "Working" };

export function AgentStatusBadge(props: { session: SessionView; compact?: boolean }) {
  const state = () => visibleAgentState(props.session);
  return (
    <span
      class={["agent-status-badge", state(), { compact: props.compact }]}
      aria-label={labels[state()]}
      title={labels[state()]}
    >
      <span class="agent-status-dot" aria-hidden="true" />
      <Show when={!props.compact}>{labels[state()]}</Show>
    </span>
  );
}
