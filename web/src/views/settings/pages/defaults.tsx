//! Defaults for agents and shells.

import { onSettled } from "solid-js";
import { useApp } from "../../../app/context";
import { useValue } from "../../../ui/reactive";
import { type ConfigField, DaemonForm } from "../ConfigPage";

export function CommandDefaultsSettings() {
  const resource = useApp().services.launchCatalog.presets;
  const catalog = useValue(resource.value);
  onSettled(() => resource.retain());
  const choices = (kind: string) => () =>
    (catalog()?.commands ?? []).flatMap((preset) => {
      const name = preset.name;
      if (!name || preset.kind !== kind) return [];
      return [{ value: name, label: name }];
    });
  const fields: readonly ConfigField[] = [
    { path: "defaults.agent", label: "Agent", options: choices("agent"), custom: true },
    { path: "defaults.agent_shell", label: "Agent shell", options: choices("shell"), custom: true },
    { path: "defaults.shell", label: "User shell", options: choices("shell"), custom: true },
  ];
  return <DaemonForm id="defaults" fields={fields} />;
}
