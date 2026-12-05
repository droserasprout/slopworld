//! Agents › Workers: initial worker instructions.

import { DaemonForm, type ConfigField } from "../ConfigPage";

const fields: readonly ConfigField[] = [
  { path: "daemon.instructions.worker_prompt", label: "Initial worker instructions", kind: "text" },
];

export function WorkersSettings() {
  return <DaemonForm id="workers" fields={fields} />;
}
