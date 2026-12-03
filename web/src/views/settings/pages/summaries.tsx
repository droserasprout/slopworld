//! Agents › Summaries: title and summary policy (mod `SummariesPage`).

import { DaemonForm, type ConfigField } from "../ConfigPage";
import { options } from "../controls";

const policies = options(["never", "Never"], ["once", "Once"], ["always", "Always"]);
const fields: readonly ConfigField[] = [
  { path: "daemon.agent_titles", label: "Codex sessions", options: policies },
  { path: "daemon.pi_titles", label: "Pi sessions", options: policies },
  { path: "daemon.task_summaries", label: "Delegated tasks", options: () => policies().slice(0, 2) },
  { path: "daemon.title_min_chars", label: "Minimum prompt length", kind: "number",
    validate: (value) => Number(value) > 2_147_483_647 ? "Enter at most 2,147,483,647 characters." : undefined },
  { path: "daemon.title_model", label: "Model" },
  { path: "daemon.summary_prompt", label: "Summarizer prompt", kind: "text" },
];

export function SummariesSettings() {
  return <DaemonForm id="summaries" fields={fields} />;
}
