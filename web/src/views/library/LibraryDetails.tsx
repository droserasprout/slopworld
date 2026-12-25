//! The pane beside the Library list: one entry's name and buttons, its facts, and its text.
//! Prompts read as Markdown or as their source; commands are coloured as shell code.

import { createEffect, createMemo, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { Value } from "../../hub/value";
import { type Fact, rowDetails } from "../../sidebar/library/libraryDetails";
import type { LibraryRow } from "../../sidebar/library/libraryModel";
import { Button } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { useValue } from "../../ui/reactive";
import { MarkdownText } from "../markdown/MarkdownText";
import { highlightCode } from "../markdown/render";
import { copyEntryText, openRowMenu, primaryAction, secondaryAction } from "./libraryActions";

/** Prompts show their source; kept from entry to entry. */
const showSource = new Value(false);

export function LibraryDetails(props: { row: LibraryRow; onBack: () => void }) {
  const app = useApp();
  const presets = useValue(app.services.launchCatalog.presets.value);
  const details = createMemo(() => rowDetails(props.row.target, presets() ?? undefined));
  return (
    <div class="library-details" aria-label={`Details: ${props.row.label}`} role="region">
      <button type="button" class="code-back library-back" onClick={() => props.onBack()}>
        <Icon slot="arrow_left" /> Library
      </button>
      <header class="library-details-head">
        <div class="library-details-title">
          <h2>{details().title}</h2>
          <p>{details().kind}</p>
        </div>
        <div class="library-detail-row">
          <Button kind="primary" onClick={() => primaryAction(app, props.row.target)}>
            {details().primary}
          </Button>
          <Show when={details().secondary}>
            <Button onClick={() => secondaryAction(app, props.row.target)}>{details().secondary}</Button>
          </Show>
          <Show when={details().more}>
            <Button
              kind="plain"
              title="More actions"
              onClick={(event) => {
                const rect = event.currentTarget.getBoundingClientRect();
                openRowMenu(app, props.row.target, { x: rect.left, y: rect.bottom });
              }}
            >
              <Icon slot="ellipsis" />
            </Button>
          </Show>
        </div>
      </header>
      <Show when={details().description}>
        <p class="library-description">{details().description}</p>
      </Show>
      <Show when={details().facts.length}>
        <dl class="library-facts">
          <For each={details().facts} keyed={(fact) => fact.label}>
            {(fact) => <FactRow fact={fact()} />}
          </For>
        </dl>
      </Show>
      <Show when={details().content}>
        {(content) => <EntryText label={content().label} text={content().text} syntax={content().syntax} />}
      </Show>
    </div>
  );
}

function FactRow(props: { fact: Fact }) {
  return (
    <>
      <dt>{props.fact.label}</dt>
      <dd data-tone={props.fact.tone}>
        <For each={props.fact.values}>
          {(value) => (
            <Show when={props.fact.code} fallback={<span>{value}</span>}>
              <code>{value}</code>
            </Show>
          )}
        </For>
      </dd>
    </>
  );
}

function EntryText(props: { label: string; text: string; syntax: "markdown" | "shell" }) {
  const app = useApp();
  const source = useValue(showSource);
  // A Library push with the same text must not rebuild it under a selection.
  const text = createMemo(() => props.text);
  const mode = (value: boolean, label: string) => (
    <button type="button" aria-pressed={source() === value ? "true" : "false"} onClick={() => showSource.set(value)}>
      {label}
    </button>
  );
  return (
    <section class="library-content" aria-label={props.label}>
      <header>
        <h3>{props.label}</h3>
        <Show when={props.syntax === "markdown"}>
          <div class="library-modes" role="group" aria-label="Show as">
            {mode(false, "Formatted")}
            {mode(true, "Source")}
          </div>
        </Show>
        <Button kind="plain" onClick={() => copyEntryText(app, props.text)}>
          Copy text
        </Button>
      </header>
      <Show when={props.syntax === "markdown"} fallback={<ShellText text={text()} />}>
        <Show when={!source()} fallback={<pre class="library-text">{text()}</pre>}>
          <MarkdownText class="library-markdown" text={text()} verbatim />
        </Show>
      </Show>
    </section>
  );
}

function ShellText(props: { text: string }) {
  let root!: HTMLDivElement;
  let stop: (() => void) | undefined;
  createEffect(
    () => props.text,
    (text) => {
      stop?.();
      const block = document.createElement("pre");
      block.className = "library-text";
      block.dataset.lang = "sh";
      const line = document.createElement("code");
      line.textContent = text;
      block.append(line);
      root.replaceChildren(block);
      stop = highlightCode(root);
    },
  );
  onSettled(() => () => stop?.());
  return <div ref={root} />;
}
