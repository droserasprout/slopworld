//! Code appearance: this device's CodeMirror reader preferences and a live preview.

import { createEffect, onCleanup } from "solid-js";
import { noteFailedImport } from "../../../app/bundleUpdates";
import { useApp } from "../../../app/context";
import { useValue } from "../../../ui/reactive";
import type { mountCode } from "../../readers/codeMirror";
import { Preview } from "../AppearanceControls";
import { type ConfigField, DaemonForm, daemonSettings } from "../ConfigPage";

const sample = `// Preview the code appearance.
fn greet(name: &str) -> String {
    format!("Hello, {name}!")
}`;

export function Reader() {
  const {
    hub,
    services: { preferences },
  } = useApp();
  const draft = daemonSettings(hub).draft("code");
  const values = useValue(draft.values);
  const layers = useValue(preferences.layers);
  const fields: readonly ConfigField[] = [
    {
      path: "codeLineNumbers",
      label: "Show line numbers",
      kind: "boolean",
      local: true,
      factoryValue: () => "true",
      read: () => String(layers().shared.codeLineNumbers !== false),
    },
  ];
  let host!: HTMLDivElement;
  let widget: ReturnType<typeof mountCode> | undefined;
  let live = true;
  // Without the editor chunk (the client was updated) the sample stays blank and the reload is offered.
  void import("../../readers/codeMirror").then(({ mountCode }) => {
    if (live) widget = mountCode(host, { text: sample, path: "sample.rs", intent: "view" });
  }, noteFailedImport);
  onCleanup(() => {
    live = false;
    widget?.destroy();
  });
  createEffect(
    () => values().codeLineNumbers !== "false",
    (numbers) => {
      host.classList.toggle("hide-numbers", !numbers);
    },
  );
  return (
    <>
      <DaemonForm
        id="code"
        fields={fields}
        afterSave={(changes) => {
          if (!Object.hasOwn(changes, "codeLineNumbers")) return;
          if (changes.codeLineNumbers === "true") preferences.reset("shared", "codeLineNumbers");
          else preferences.set("shared", "codeLineNumbers", false);
        }}
      />
      <Preview>
        <div class="code-reader code-preview" ref={host} />
      </Preview>
    </>
  );
}
