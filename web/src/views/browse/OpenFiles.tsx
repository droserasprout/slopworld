//! The Open list on top of the Code column: every file and diff on show, in Code or beside an
//! agent. An italic row is a preview the next click replaces; double-click keeps it.

import { For, Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import { keyboardRows } from "../../sidebar/browse/keyboardRows";
import { foldedIds, setFolded } from "../../sidebar/tree/folds";
import { OPEN_SECTION, type ViewNode } from "../../sidebar/tree/nodes";
import { openViewNodes } from "../../sidebar/tree/policy";
import { Icon } from "../../ui/kit/Icon";
import { type MenuItem, openMenu } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { PANE_MIME } from "../../workspace/drag";
import { CODE_PLACE } from "../../workspace/layout";
import { readerRowMenu } from "../files/FileMenu";
import { readerStatus, soleMainCheckout } from "../readers/readerStatus";
import { pinFileView } from "../readers/targets";
import { viewDefinition } from "../registry";
import { besideTerminal, moveBeside, moveToCode } from "./codeScreen";

/** A file pane's menu, also opened from the top bar. */
export function viewMenuItems(app: AppContext, node: ViewNode): MenuItem[] {
  const scope = app.services.projects.knownScopes.get().find(({ key }) => key === node.props.scope);
  const terminal = besideTerminal(app);
  const items: MenuItem[] = [];
  if (scope && node.props.path) {
    const line = Number(node.props.line) || undefined;
    const collection = node.collection === "search" ? "search" : "files";
    items.push(...readerRowMenu(app, { scope, path: node.props.path }, { line, collection }));
    if (items.length) items.push({ label: "", separator: true });
  }
  if (!node.pinned) items.push({ label: "Keep open", run: () => pinFileView(app, node.paneId) });
  if (node.props.place !== CODE_PLACE) items.push({ label: "Move to Code", run: () => moveToCode(app, node.paneId) });
  else if (terminal) items.push({ label: `Open beside ${terminal.session}`, run: () => moveBeside(app, node.paneId) });
  items.push({ label: "Close", run: () => app.workspace.close(node.paneId) });
  return items;
}

export function OpenFiles() {
  const app = useApp();
  const layout = useValue(app.workspace.layout);
  const layers = useValue(app.services.preferences.layers);
  const files = () => openViewNodes(layout());
  const folded = () => foldedIds(layers().device).has(OPEN_SECTION);
  return (
    <Show when={files().length}>
      <section class="open-files" aria-label="Open files">
        <button
          type="button"
          class="code-heading"
          aria-expanded={folded() ? "false" : "true"}
          onClick={() => setFolded(app.services.preferences, [OPEN_SECTION], !folded())}
        >
          <Icon slot={folded() ? "chevron_right" : "chevron_down"} />
          <span class="code-heading-label">Open</span>
          <span class="browse-figure faint">{files().length}</span>
        </button>
        <Show when={!folded()}>
          <div class="browse-tree" role="listbox" aria-label="Open files" ref={keyboardRows}>
            <For each={files()} keyed={(node) => node.id}>
              {(node) => <OpenRow node={node()} />}
            </For>
          </div>
        </Show>
      </section>
    </Show>
  );
}

function OpenRow(props: { node: ViewNode }) {
  const app = useApp();
  const scopes = useValue(app.services.projects.knownScopes);
  const selected = useValue(app.services.projects.selected);
  const focused = useValue(app.workspace.focused);
  const unsaved = useValue(app.workspace.unsaved);
  const scope = () => scopes().find(({ key }) => key === props.node.props.scope);
  const reader = () =>
    readerStatus(props.node.view, props.node.props, {
      scope: scope(),
      soleMain: soleMainCheckout(scope(), selected()),
    });
  const title = () => reader()?.title ?? viewDefinition(props.node.view)?.title(props.node.props) ?? props.node.view;
  const beside = () => props.node.props.place !== CODE_PLACE;
  return (
    <div
      class={["browse-row", "open-file", `reader-${reader()?.action}`, { preview: !props.node.pinned }]}
      role="option"
      tabindex="-1"
      aria-selected={focused() === props.node.paneId ? "true" : "false"}
      data-pane={props.node.paneId}
      title={`${reader()?.tooltip ?? title()}${beside() ? "\n\nShown beside an agent." : ""}${
        props.node.pinned ? "" : "\n\nPreview: the next file replaces it. Double-click to keep it open."
      }`}
      onClick={() => app.workspace.focus(props.node.paneId)}
      onDblClick={() => pinFileView(app, props.node.paneId)}
      draggable="true"
      onDragStart={(event) => event.dataTransfer?.setData(PANE_MIME, props.node.paneId)}
      onMouseDown={(event) => {
        if (event.button === 1) event.preventDefault();
      }}
      onAuxClick={(event) => {
        if (event.button === 1) app.workspace.close(props.node.paneId);
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        openMenu(event.clientX, event.clientY, viewMenuItems(app, props.node));
      }}
    >
      <Icon slot={reader()?.icon ?? "dot"} class="browse-icon open-file-mark" />
      <span class="browse-label">{title()}</span>
      <Show when={unsaved().has(props.node.paneId)}>
        <span class="unsaved-dot" role="img" aria-label="Unsaved changes" title="Unsaved changes" />
      </Show>
      <span class="open-file-context">{beside() ? "beside agent" : (scope()?.label ?? "")}</span>
      <button
        type="button"
        class="browse-action open-file-close"
        aria-label={`Close ${title()}`}
        title="Close"
        onClick={(event) => {
          event.stopPropagation();
          app.workspace.close(props.node.paneId);
        }}
      >
        <Icon slot="cross" class="browse-icon" />
      </button>
    </div>
  );
}
