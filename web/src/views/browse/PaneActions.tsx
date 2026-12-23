//! What a file pane's own header offers besides the file: keep a preview, move it between Code
//! and an agent's side, and close it.

import { Show } from "solid-js";
import { useApp } from "../../app/context";
import { Button } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { useValue } from "../../ui/reactive";
import { inCode, type PaneRef } from "../../workspace/layout";
import { pinFileView } from "../readers/targets";
import { besideTerminal, moveBeside, moveToCode } from "./codeScreen";

export function PaneActions(props: { pane: PaneRef }) {
  const app = useApp();
  const layout = useValue(app.workspace.layout);
  const terminal = () => (layout(), besideTerminal(app));
  return (
    <span class="pane-actions">
      <Show when={props.pane.props.pinned !== "1"}>
        <Button
          kind="plain"
          title="This is a preview: the next file replaces it"
          onClick={() => pinFileView(app, props.pane.id)}
        >
          Keep open
        </Button>
      </Show>
      <Show
        when={inCode(props.pane)}
        fallback={
          <Button kind="plain" onClick={() => moveToCode(app, props.pane.id)}>
            Open in Code
          </Button>
        }
      >
        <Show when={terminal()}>
          {(target) => (
            <span class="wide-only">
              <Button kind="plain" onClick={() => moveBeside(app, props.pane.id)}>
                {`Beside ${target().session}`}
              </Button>
            </span>
          )}
        </Show>
      </Show>
      <button
        type="button"
        class="browse-action pane-close"
        aria-label="Close file"
        title="Close file"
        onClick={() => app.workspace.close(props.pane.id)}
      >
        <Icon slot="cross" class="browse-icon" />
      </button>
    </span>
  );
}
