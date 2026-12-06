//! Defaults for agents, shells and the host editor.

import { onSettled } from "solid-js";
import { useApp } from "../../../app/context";
import { useValue } from "../../../ui/reactive";
import { type ConfigField, DaemonForm } from "../ConfigPage";
import { options } from "../controls";

export function CommandDefaultsSettings() {
  const resource = useApp().services.launchCatalog.presets;
  const catalog = useValue(resource.value);
  onSettled(() => resource.retain());
  const choices = (kind: string) => () =>
    (catalog()?.commands ?? []).flatMap((preset) => {
      const name = preset.name;
      if (!name || preset.kind !== kind) return [];
      return [
        { value: name, label: name },
        ...preset.variants.map((variant) => ({
          value: `${name}/${variant.name}`,
          label: `${name}/${variant.name}`,
        })),
      ];
    });
  const fields: readonly ConfigField[] = [
    { path: "defaults.agent", label: "Agent", options: choices("agent"), custom: true },
    { path: "defaults.agent_shell", label: "Agent shell", options: choices("shell"), custom: true },
    { path: "defaults.shell", label: "User shell", options: choices("shell"), custom: true },
    {
      path: "commands.editor",
      label: "Editor",
      custom: true,
      options: options(
        ["auto", "Auto"],
        ["micro", "micro"],
        ["nano", "nano"],
        ["vim", "vim"],
        ["nvim", "Neovim"],
        ["emacsclient -c", "Emacs client"],
      ),
    },
  ];
  return <DaemonForm id="defaults" fields={fields} />;
}
