//! Code appearance: the shared CodeMirror reader preferences and a live preview.

import { createEffect, onCleanup } from "solid-js";
import { noteFailedImport } from "../../../app/bundleUpdates";
import { useApp } from "../../../app/context";
import { useValue } from "../../../ui/reactive";
import type { mountCode } from "../../readers/codeMirror";
import { Preview } from "../AppearanceControls";
import { controls, Group } from "../controls";

const sample = `// Preview the code appearance.
fn greet(name: &str) -> String {
    format!("Hello, {name}!")
}`;

export function Reader() {
  const c = controls();
  const layers = useValue(useApp().services.preferences.layers);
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
    () => layers().shared.codeLineNumbers !== false,
    (numbers) => {
      host.classList.toggle("hide-numbers", !numbers);
    },
  );
  return (
    <>
      <Group title="Text" scope="shared">
        {c.check("shared", "codeLineNumbers", "Show line numbers", true)}
      </Group>
      <Preview>
        <div class="code-reader code-preview" ref={host} />
      </Preview>
    </>
  );
}
