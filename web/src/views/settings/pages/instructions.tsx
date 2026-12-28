//! Agents › Instructions: the editable rules of the agent briefing. An empty stored text
//! stands for the built-in one, which follows daemon updates.

import { useApp } from "../../../app/context";
import type { Config, ConfigResult } from "../../../protocol/gen/slopworld_pb";
import { TextArea } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { briefingTextError, FINISHING_LIMIT, RULE_LIMIT, textLength } from "../../briefingText";
import { type ConfigField, DaemonForm, daemonSettings } from "../ConfigPage";
import type { Fields } from "../draft";

const rules = [
  { key: "worktrees", label: "Worktrees", limit: RULE_LIMIT },
  { key: "delegation", label: "Delegation", limit: RULE_LIMIT },
  { key: "board", label: "Board", limit: RULE_LIMIT },
  { key: "finishing", label: "Finishing", limit: FINISHING_LIMIT },
  { key: "asking", label: "Asking the user", limit: RULE_LIMIT },
] as const;
type RuleKey = (typeof rules)[number]["key"];

const textPath = (key: RuleKey) => `daemon.instructions.${key}.text`;

type Builtin = NonNullable<ConfigResult["metadata"]>["builtinInstructions"];

export function instructionFields(builtin: Builtin): readonly ConfigField[] {
  return rules.flatMap(({ key, label, limit }): ConfigField[] => {
    const text = builtin?.[key]?.text ?? "";
    return [
      { path: `daemon.instructions.${key}.enabled`, label: `${label}: include in the briefing`, kind: "boolean" },
      {
        path: textPath(key),
        label: `${label}: text`,
        kind: "text",
        read: (config: Config) => config.daemon?.instructions?.[key]?.text.trim() || text,
        factoryValue: () => text,
        validate: (value) => briefingTextError(value, limit),
        control: (value, edit) => (
          <>
            <TextArea label={`${label}: text`} value={value()} rows={7} onInput={edit} />
            <small class="field-hint">
              {textLength(value())} of {limit} characters
            </small>
          </>
        ),
      },
    ];
  });
}

/** What a save stores: a blank or built-in text becomes empty, so it follows updates. */
export function storedInstructions(changes: Fields, builtin: Builtin): Fields {
  const stored = { ...changes };
  for (const { key } of rules) {
    const text = stored[textPath(key)]?.trim();
    if (text !== undefined && (!text || text === builtin?.[key]?.text)) stored[textPath(key)] = "";
  }
  return stored;
}

export function InstructionsSettings() {
  const config = useValue(daemonSettings(useApp().hub).config.value);
  const builtin = () => config()?.metadata?.builtinInstructions;
  return (
    <>
      <p class="settings-scope">
        Every agent's briefing includes these rules. Changes reach an agent at its next start, after compaction, or when
        it runs <code>slopctl prime</code>. An agent without the permission for a rule gets a fixed line instead, or
        nothing. <code>{"{{ in_progress }}"}</code>, <code>{"{{ review }}"}</code> and <code>{"{{ blocked }}"}</code>{" "}
        become the names of the board's columns with those roles.
      </p>
      <DaemonForm
        id="instructions"
        fields={instructionFields(builtin())}
        save={(changes, apply) => apply(storedInstructions(changes, builtin()))}
      />
    </>
  );
}
