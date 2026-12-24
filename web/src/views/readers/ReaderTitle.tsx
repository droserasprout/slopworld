//! A file pane's name in its own header: the action's icon, the file, its checkout and path.
//! Right-click opens the file's menu, as on its Open row.

import { Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import { viewNodeId } from "../../sidebar/tree/nodes";
import { viewCollection } from "../../sidebar/tree/policy";
import { Icon } from "../../ui/kit/Icon";
import { openMenu } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import type { PaneRef } from "../../workspace/layout";
import { viewMenuItems } from "../browse/OpenFiles";
import { type ReaderStatus, readerStatus, soleMainCheckout } from "./readerStatus";

/** What the pane shows, or null while it is not a reader. */
export function useReaderStatus(pane: () => PaneRef | null | undefined) {
  const { projects } = useApp().services;
  const scopes = useValue(projects.knownScopes);
  const selected = useValue(projects.selected);
  return () => {
    const current = pane();
    if (!current) return null;
    const scope = scopes().find(({ key }) => key === current.props.scope);
    return readerStatus(current.view, current.props, {
      scope,
      soleMain: soleMainCheckout(scope, selected()),
      session: current.props.session,
    });
  };
}

/** The menu of the file a pane shows. */
export function openReaderMenu(app: AppContext, pane: PaneRef, x: number, y: number): void {
  openMenu(
    x,
    y,
    viewMenuItems(app, {
      kind: "view",
      id: viewNodeId(pane.id),
      paneId: pane.id,
      view: pane.view,
      props: pane.props,
      collection: viewCollection(pane.view, pane.props) ?? "files",
      pinned: pane.props.pinned === "1",
      shown: true,
    }),
  );
}

/** The action's icon, the file, then its checkout and path. */
export function ReaderName(props: { status: ReaderStatus; note?: string }) {
  /** A file at the checkout's root is its own path. */
  const context = () => (props.status.context === props.status.title ? "" : props.status.context);
  const tail = () => [context(), props.note].filter(Boolean).join(" · ");
  return (
    <>
      <span class={["topbar-mark", `reader-${props.status.action}`]} aria-hidden="true">
        <Icon slot={props.status.icon} />
      </span>
      <span class="topbar-name">{props.status.title}</span>
      <Show when={tail() || props.status.mainRoot}>
        <span class="topbar-tail">
          <Show when={props.status.mainRoot}>
            <span class="topbar-root" title="Main checkout">
              <Icon slot="root" />
            </span>
          </Show>
          {tail()}
        </span>
      </Show>
    </>
  );
}

export function ReaderTitle(props: { pane: PaneRef }) {
  const app = useApp();
  const status = useReaderStatus(() => props.pane);
  return (
    <span
      class="reader-path"
      title={status()?.tooltip}
      onContextMenu={(event) => {
        event.preventDefault();
        openReaderMenu(app, props.pane, event.clientX, event.clientY);
      }}
    >
      <Show when={status()}>
        {/* A diff's label says which: staged, unstaged or committed. */}
        {(shown) => (
          <ReaderName status={shown()} note={shown().action === "diff" ? props.pane.props.label : undefined} />
        )}
      </Show>
    </span>
  );
}
