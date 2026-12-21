//! The project editor's Checks tab: the commands that check a worktree, and the land and
//! finish gates that require them, and whether agent-written flows need approval.
//! `projectDraft` validates and maps the draft.

import { type Accessor, For, type Setter, Show } from "solid-js";
import { Button, Checkbox, Field, Status, TextInput } from "../../ui/kit/Fields";
import type { DraftCheck, DraftGates } from "./projectDraft";

export type CheckRow = DraftCheck & { readonly id: number };

export function ChecksTab(props: {
  checks: Accessor<readonly CheckRow[]>;
  setChecks: Setter<CheckRow[]>;
  add: () => void;
  gates: Accessor<DraftGates>;
  setGates: Setter<DraftGates>;
}) {
  const { checks, setChecks, gates, setGates } = props;
  const gate = (patch: Partial<DraftGates>) => setGates((current) => ({ ...current, ...patch }));
  return (
    <>
      <Status>
        Each check runs `sh -c COMMAND` in a worktree, in a sandbox of its own with no daemon access. Paths limit a
        check to changes under them; a check with none runs for every change.
      </Status>
      <Checkbox
        label="Land needs a passed run of every needed check on the exact tree"
        checked={() => gates().requireChecks}
        onChange={(requireChecks) => gate({ requireChecks })}
      />
      <Checkbox
        label="Land needs a signature on every landed commit"
        checked={() => gates().requireSigned}
        onChange={(requireSigned) => gate({ requireSigned })}
      />
      <Checkbox
        label="Run the checks when a worker finishes a task, and send failures back to it"
        checked={() => gates().finishGate}
        onChange={(finishGate) => gate({ finishGate })}
      />
      <Show when={gates().finishGate}>
        <Field label="Failed rounds sent back before the task settles">
          <TextInput type="number" value={gates().retries} onInput={(retries) => gate({ retries })} />
        </Field>
      </Show>
      <Checkbox
        label="Agent-written flows need your approval before they can be turned on"
        checked={() => gates().flowApproval}
        onChange={(flowApproval) => gate({ flowApproval })}
      />
      <div class="browse-toolbar">
        <Button onClick={props.add}>Add check</Button>
      </div>
      <Show when={!checks().length}>
        <Status>No checks. Land and the finish gate have nothing to run.</Status>
      </Show>
      <For each={checks()} keyed={(check) => check.id}>
        {(check) => {
          const update = (patch: Partial<DraftCheck>) =>
            setChecks((rows) => rows.map((row) => (row.id === check().id ? { ...row, ...patch } : row)));
          return (
            <div class="check-row">
              <Field label="Name">
                <TextInput value={check().name} onInput={(name) => update({ name })} />
              </Field>
              <Field label="Command">
                <TextInput monospace value={check().command} onInput={(command) => update({ command })} />
              </Field>
              <Field label="Paths" hint="Prefixes, space separated">
                <TextInput monospace value={check().paths} onInput={(paths) => update({ paths })} />
              </Field>
              <Field label="Time limit (s)">
                <TextInput type="number" value={check().timeout} onInput={(timeout) => update({ timeout })} />
              </Field>
              <Checkbox label="Network" checked={() => check().network} onChange={(network) => update({ network })} />
              <Button onClick={() => setChecks((rows) => rows.filter(({ id }) => id !== check().id))}>Remove</Button>
            </div>
          );
        }}
      </For>
    </>
  );
}
