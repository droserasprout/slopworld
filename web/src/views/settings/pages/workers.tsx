//! Agents › Workers: initial worker instructions and the running-worker cap.

import { type ConfigField, DaemonForm } from "../ConfigPage";

const fields: readonly ConfigField[] = [
  { path: "daemon.instructions.worker_prompt", label: "Initial worker instructions", kind: "text" },
  { path: "daemon.workers.max_running", label: "Most running workers (0: no limit)", kind: "number" },
];

export function WorkersSettings() {
  return <DaemonForm id="workers" fields={fields} />;
}
