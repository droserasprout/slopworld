//! Card labels and checklist in the card window. Each edit is one `BoardEdit`; the
//! daemon's reply redraws the card, so these editors hold only the text being typed.

import { createSignal, For, Show } from "solid-js";
import type { JSX } from "@solidjs/web";
import type { BoardChange } from "../../app/services/boards";
import type { BoardCard, BoardCheckItem, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { Icon } from "../../ui/kit/Icon";
import { checklistProgress, labelHue, labelSuggestions } from "./boardModel";

/** The daemon's limit on one label (`LABEL_LIMIT`). */
const LABEL_LIMIT = 40;

/** Enter submits and Escape cancels, without letting Escape close the card window. */
function entryKeys(submit: () => void, cancel: () => void) {
  return (event: KeyboardEvent) => {
    if (event.key === "Enter") {
      event.preventDefault();
      submit();
    } else if (event.key === "Escape") {
      event.preventDefault();
      cancel();
    }
  };
}

export function CardLabels(props: {
  board: ProjectBoard;
  card: BoardCard;
  writable: boolean;
  editable: boolean;
  save: (body: BoardChange) => Promise<void>;
}): JSX.Element {
  const [open, setOpen] = createSignal(false);
  const [text, setText] = createSignal("");
  const [focused, setFocused] = createSignal(false);
  let field!: HTMLInputElement;

  const suggestions = () => focused() ? labelSuggestions(props.board, props.card, text()).slice(0, 6) : [];
  const reset = () => {
    setText("");
    if (field) field.value = "";
  };
  const close = () => {
    reset();
    setOpen(false);
  };
  const add = (label: string) => {
    const name = label.trim();
    if (!props.editable || !name) return;
    void props.save({ action: "label", text: name }).then(() => {
      if (text().trim() === name) reset();
    }, () => {});
  };

  return (
    <section class="card-section" aria-label="Labels">
      <h3>Labels</h3>
      <div class="card-labels">
        <For each={props.card.labels} keyed={(label) => label.toLowerCase()}>
          {(label) => (
            <span class="board-label" style={{ "--label-hue": labelHue(label()) }}>
              {label()}
              <Show when={props.writable}>
                <button type="button" class="board-label-remove" aria-label={`Remove label ${label()}`} title="Remove label"
                  disabled={!props.editable} onClick={() => void props.save({ action: "unlabel", text: label() }).catch(() => {})}>
                  <Icon slot="cross" />
                </button>
              </Show>
            </span>
          )}
        </For>
        <Show when={!props.card.labels.length && !props.writable}>
          <p class="card-empty">No labels.</p>
        </Show>
        <Show when={props.writable}>
          <Show when={open()} fallback={
            <button type="button" class="card-add-link" disabled={!props.editable} onClick={() => setOpen(true)}>
              <Icon slot="add" /> Add label
            </button>
          }>
            <div class="card-link-field card-label-field">
              <input ref={(element) => { field = element; queueMicrotask(() => element.focus()); }} class="input"
                aria-label="Label" placeholder="Label" autocomplete="off" maxlength={LABEL_LIMIT} value={text()}
                onInput={(event) => setText(event.currentTarget.value)}
                onFocus={() => setFocused(true)}
                onBlur={() => setTimeout(() => setFocused(false), 120)}
                onKeyDown={entryKeys(() => add(text()), close)} />
              <Show when={suggestions().length}>
                <ul class="card-link-suggestions" role="listbox" aria-label="Labels on this board">
                  <For each={suggestions()}>
                    {(label) => (
                      <li role="option" aria-selected="false" onMouseDown={(event) => { event.preventDefault(); add(label); }}>
                        {label}
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
            </div>
            <button type="button" class="board-icon-button" aria-label="Done" title="Done" onClick={close}>
              <Icon slot="cross" />
            </button>
          </Show>
        </Show>
      </div>
    </section>
  );
}

export function CardChecklist(props: {
  card: BoardCard;
  writable: boolean;
  editable: boolean;
  save: (body: BoardChange) => Promise<void>;
}): JSX.Element {
  const [adding, setAdding] = createSignal(false);
  const [text, setText] = createSignal("");
  let field!: HTMLInputElement;

  const progress = () => checklistProgress(props.card);
  const percent = () => progress().total ? Math.round((progress().done / progress().total) * 100) : 0;
  const close = () => {
    setText("");
    setAdding(false);
  };
  const add = () => {
    const item = text().trim();
    if (!props.editable || !item) return;
    // Keep the field open for the next item, as in a list editor.
    void props.save({ action: "add-check", text: item }).then(() => {
      if (text().trim() !== item) return;
      setText("");
      if (field) field.value = "";
    }, () => {});
  };

  return (
    <section class="card-section" aria-label="Checklist">
      <h3><Icon slot="check" /> Checklist</h3>
      <Show when={progress().total}>
        <div class="card-checklist-progress">
          <span>{percent()}%</span>
          <span class="card-checklist-bar" role="progressbar" aria-valuemin={0} aria-valuemax={progress().total}
            aria-valuenow={progress().done} aria-label="Checklist progress">
            <span style={{ width: `${percent()}%` }} />
          </span>
        </div>
      </Show>
      <ul class="card-checklist">
        <For each={props.card.checklist} keyed={(item) => item.id.toString()}>
          {(item) => <CheckRow item={item()} writable={props.writable} editable={props.editable} save={props.save} />}
        </For>
      </ul>
      <Show when={!progress().total && !props.writable}>
        <p class="card-empty">No checklist.</p>
      </Show>
      <Show when={props.writable}>
        <Show when={adding()} fallback={
          <button type="button" class="card-add-link" disabled={!props.editable} onClick={() => setAdding(true)}>
            <Icon slot="add" /> Add an item
          </button>
        }>
          <div class="card-link-editor">
            <input ref={(element) => { field = element; queueMicrotask(() => element.focus()); }} class="input"
              aria-label="Checklist item" placeholder="Add an item" autocomplete="off" value={text()}
              onInput={(event) => setText(event.currentTarget.value)}
              onKeyDown={entryKeys(add, close)} />
            <button type="button" class="btn primary" disabled={!props.editable || !text().trim()} onClick={add}>Add</button>
            <button type="button" class="board-icon-button" aria-label="Cancel" title="Cancel" onClick={close}>
              <Icon slot="cross" />
            </button>
          </div>
        </Show>
      </Show>
    </section>
  );
}

/** One item: a checkbox, its text (click to edit when writable) and a remove button. */
function CheckRow(props: {
  item: BoardCheckItem;
  writable: boolean;
  editable: boolean;
  save: (body: BoardChange) => Promise<void>;
}): JSX.Element {
  // Null until edited, so a polled snapshot never replaces text being typed.
  const [draft, setDraft] = createSignal<string | null>(null);
  const entry = () => ({ entryId: props.item.id });
  const quiet = (body: BoardChange) => void props.save({ ...entry(), ...body }).catch(() => {});
  const commit = () => {
    const text = draft()?.trim();
    setDraft(null);
    if (text && text !== props.item.text) quiet({ action: "edit-check", text });
  };

  return (
    <li class={["card-check", { done: props.item.done }]}>
      <input type="checkbox" checked={props.item.done} disabled={!props.editable}
        aria-label={`${props.item.done ? "Uncheck" : "Check"} ${props.item.text}`}
        onChange={(event) => {
          // Show the committed state until the daemon answers.
          event.currentTarget.checked = props.item.done;
          quiet({ action: props.item.done ? "uncheck" : "check" });
        }} />
      <Show when={draft() !== null} fallback={
        <Show when={props.writable} fallback={<span class="card-check-text">{props.item.text}</span>}>
          <button type="button" class="card-check-text editable" disabled={!props.editable}
            onClick={() => setDraft(props.item.text)}>{props.item.text}</button>
        </Show>
      }>
        <input class="input card-check-edit" aria-label="Checklist item" value={draft() ?? ""}
          ref={(element) => queueMicrotask(() => element.focus())}
          onInput={(event) => setDraft(event.currentTarget.value)}
          onBlur={commit}
          onKeyDown={entryKeys(commit, () => setDraft(null))} />
      </Show>
      <Show when={props.writable}>
        <button type="button" class="board-icon-button card-check-remove" aria-label={`Remove ${props.item.text}`}
          title="Remove item" disabled={!props.editable} onClick={() => quiet({ action: "remove-check" })}>
          <Icon slot="cross" />
        </button>
      </Show>
    </li>
  );
}
