//! The Permissions tab of the agent, worker and template editor: one row per permission.

import { For } from "solid-js";
import type { SessionDraft } from "../../app/services/sessions";
import { Segmented } from "../../ui/kit/Segmented";
import { permissionFields, permissionLevel, withPermissions } from "./agentPermissions";

export function AgentPermissionsForm(props: { draft: SessionDraft; patch: (update: Partial<SessionDraft>) => void }) {
  const permissions = () => props.draft.permissions;
  return (
    <For each={permissionFields}>
      {({ key, label, options, tip }) => (
        <Segmented
          label={label}
          tip={tip}
          options={options}
          value={() => permissionLevel(permissions(), key)}
          onChange={(value) => props.patch({ permissions: withPermissions(permissions(), { [key]: value }) })}
        />
      )}
    </For>
  );
}
