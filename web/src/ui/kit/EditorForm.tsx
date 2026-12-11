//! The tabbed editor dialog shared by the agent, template and project editors: the
//! tab rail, a body that locks while saving, Cancel and Save, and the save status.

import type { JSX } from "@solidjs/web";
import type { Accessor } from "solid-js";
import { Button, Status } from "./Fields";
import { TabbedForm } from "./TabbedForm";

export function EditorForm<K extends string>(props: {
  /** Classes of the form and of its fieldset. */
  class: string;
  fieldsClass: string;
  tabs: readonly { key: K; label: string; badge?: string }[];
  active: Accessor<K>;
  onSelect: (key: K) => void;
  busy: boolean;
  error: string | null;
  /** Whether Save is enabled; by default, whenever nothing is being saved. */
  canSave?: boolean;
  /** Footer buttons before Cancel. */
  actions?: JSX.Element;
  onSubmit: (event: SubmitEvent) => void;
  close: () => void;
  children: JSX.Element;
}) {
  return (
    <form class={props.class} aria-busy={props.busy ? "true" : "false"} onSubmit={props.onSubmit}>
      <TabbedForm
        tabs={props.tabs}
        active={props.active}
        onSelect={props.onSelect}
        footer={
          <>
            {props.actions}
            <Button onClick={props.close} disabled={props.busy}>
              Cancel
            </Button>
            <Button type="submit" kind="primary" disabled={!(props.canSave ?? !props.busy)}>
              Save
            </Button>
          </>
        }
      >
        <fieldset class={props.fieldsClass} disabled={props.busy}>
          {props.children}
        </fieldset>
      </TabbedForm>
      <div role="status">
        <Status busy={props.busy} error={props.error} />
      </div>
    </form>
  );
}
