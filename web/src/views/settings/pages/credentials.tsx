//! Integrations › Credentials: provider key file paths.

import { type ConfigField, DaemonForm } from "../ConfigPage";

const fields: readonly ConfigField[] = [
  { path: "daemon.claude_credentials", label: "Anthropic credentials file" },
  { path: "daemon.openai_credentials", label: "OpenAI / Codex credentials file" },
  { path: "daemon.openrouter_key_file", label: "OpenRouter key file" },
];

export function CredentialsSettings() {
  return <DaemonForm id="credentials" fields={fields} />;
}
