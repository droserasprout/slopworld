//! Card labels and checklist in the card window. Each edit is one `BoardEdit`; the
//! daemon's reply redraws the card, so these editors hold only the text being typed.

import type { JSX } from "@solidjs/web";
import { createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { type BoardChange, PICTURE_LIMIT, PICTURE_TYPES } from "../../app/services/boards";
import type { BoardAttachment, BoardCard, BoardCheckItem, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { Icon } from "../../ui/kit/Icon";
import { checklistProgress, labelHue, labelSuggestions } from "./boardModel";
import { quietly } from "./cardActions";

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

  const suggestions = () => (focused() ? labelSuggestions(props.board, props.card, text()).slice(0, 6) : []);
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
    void props.save({ action: "label", text: name }).then(
      () => {
        if (text().trim() === name) reset();
      },
      () => {},
    );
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
                <button
                  type="button"
                  class="board-label-remove"
                  aria-label={`Remove label ${label()}`}
                  title="Remove label"
                  disabled={!props.editable}
                  onClick={() => quietly(props.save)({ action: "unlabel", text: label() })}
                >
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
          <Show
            when={open()}
            fallback={
              <button type="button" class="card-add-link" disabled={!props.editable} onClick={() => setOpen(true)}>
                <Icon slot="add" /> Add label
              </button>
            }
          >
            <div class="card-link-field card-label-field">
              <input
                ref={(element) => {
                  field = element;
                  queueMicrotask(() => element.focus());
                }}
                class="input"
                aria-label="Label"
                placeholder="Label"
                autocomplete="off"
                maxlength={LABEL_LIMIT}
                value={text()}
                onInput={(event) => setText(event.currentTarget.value)}
                onFocus={() => setFocused(true)}
                onBlur={() => setTimeout(() => setFocused(false), 120)}
                onKeyDown={entryKeys(() => add(text()), close)}
              />
              <Show when={suggestions().length}>
                <ul class="card-link-suggestions" role="listbox" aria-label="Labels on this board">
                  <For each={suggestions()}>
                    {(label) => (
                      <li
                        role="option"
                        aria-selected="false"
                        onMouseDown={(event) => {
                          event.preventDefault();
                          add(label);
                        }}
                      >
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
  const percent = () => (progress().total ? Math.round((progress().done / progress().total) * 100) : 0);
  const close = () => {
    setText("");
    setAdding(false);
  };
  const add = () => {
    const item = text().trim();
    if (!props.editable || !item) return;
    // Keep the field open for the next item, as in a list editor.
    void props.save({ action: "add-check", text: item }).then(
      () => {
        if (text().trim() !== item) return;
        setText("");
        if (field) field.value = "";
      },
      () => {},
    );
  };

  return (
    <section class="card-section" aria-label="Checklist">
      <h3>
        <Icon slot="check" /> Checklist
      </h3>
      <Show when={progress().total}>
        <div class="card-checklist-progress">
          <span>{percent()}%</span>
          <span
            class="card-checklist-bar"
            role="progressbar"
            aria-valuemin={0}
            aria-valuemax={progress().total}
            aria-valuenow={progress().done}
            aria-label="Checklist progress"
          >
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
        <Show
          when={adding()}
          fallback={
            <button type="button" class="card-add-link" disabled={!props.editable} onClick={() => setAdding(true)}>
              <Icon slot="add" /> Add an item
            </button>
          }
        >
          <div class="card-link-editor">
            <input
              ref={(element) => {
                field = element;
                queueMicrotask(() => element.focus());
              }}
              class="input"
              aria-label="Checklist item"
              placeholder="Add an item"
              autocomplete="off"
              value={text()}
              onInput={(event) => setText(event.currentTarget.value)}
              onKeyDown={entryKeys(add, close)}
            />
            <button type="button" class="btn primary" disabled={!props.editable || !text().trim()} onClick={add}>
              Add
            </button>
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
  const quiet = (body: BoardChange) => quietly(props.save)({ ...entry(), ...body });
  const commit = () => {
    const text = draft()?.trim();
    setDraft(null);
    if (text && text !== props.item.text) quiet({ action: "edit-check", text });
  };

  return (
    <li class={["card-check", { done: props.item.done }]}>
      <input
        type="checkbox"
        checked={props.item.done}
        disabled={!props.editable}
        aria-label={`${props.item.done ? "Uncheck" : "Check"} ${props.item.text}`}
        onChange={(event) => {
          // Show the committed state until the daemon answers.
          event.currentTarget.checked = props.item.done;
          quiet({ action: props.item.done ? "uncheck" : "check" });
        }}
      />
      <Show
        when={draft() !== null}
        fallback={
          <Show when={props.writable} fallback={<span class="card-check-text">{props.item.text}</span>}>
            <button
              type="button"
              class="card-check-text editable"
              disabled={!props.editable}
              onClick={() => setDraft(props.item.text)}
            >
              {props.item.text}
            </button>
          </Show>
        }
      >
        <input
          class="input card-check-edit"
          aria-label="Checklist item"
          value={draft() ?? ""}
          ref={(element) => queueMicrotask(() => element.focus())}
          onInput={(event) => setDraft(event.currentTarget.value)}
          onBlur={commit}
          onKeyDown={entryKeys(commit, () => setDraft(null))}
        />
      </Show>
      <Show when={props.writable}>
        <button
          type="button"
          class="board-icon-button card-check-remove"
          aria-label={`Remove ${props.item.text}`}
          title="Remove item"
          disabled={!props.editable}
          onClick={() => quiet({ action: "remove-check" })}
        >
          <Icon slot="cross" />
        </button>
      </Show>
    </li>
  );
}

/** Image files among pasted or dropped data. */
export function pictureFiles(data: DataTransfer | null): File[] {
  return [...(data?.files ?? [])].filter((file) => file.type.startsWith("image/"));
}

/**
 * Attach pictures one at a time: the board service saves one change at a time.
 * Returns why a file was skipped, or null.
 */
export async function attachPictures(
  files: readonly File[],
  save: (body: BoardChange) => Promise<void>,
): Promise<string | null> {
  let skipped: string | null = null;
  for (const file of files) {
    if (!PICTURE_TYPES.includes(file.type)) {
      skipped = `${file.name || "The picture"} is not a PNG, JPEG, GIF or WebP image.`;
      continue;
    }
    if (file.size > PICTURE_LIMIT) {
      skipped = `${file.name || "The picture"} is larger than 10 MiB.`;
      continue;
    }
    const data = new Uint8Array(await file.arrayBuffer());
    await save({ action: "attach", kind: file.type, text: file.name, data });
  }
  return skipped;
}

export function CardPictures(props: {
  card: BoardCard;
  writable: boolean;
  editable: boolean;
  save: (body: BoardChange) => Promise<void>;
  onError: (message: string | null) => void;
}): JSX.Element {
  const [shown, setShown] = createSignal<{ id: string; url: string; name: string } | null>(null);
  let picker!: HTMLInputElement;

  const pick = () => {
    const files = [...(picker.files ?? [])];
    picker.value = "";
    void attachPictures(files, props.save).then(
      (skipped) => {
        if (skipped) props.onError(skipped);
      },
      () => {},
    );
  };

  return (
    <Show when={props.card.attachments.length || props.writable}>
      <section class="card-section" aria-label="Pictures">
        <h3>Pictures</h3>
        <Show when={props.card.attachments.length}>
          <ul class="card-pictures">
            <For each={props.card.attachments} keyed={(picture) => picture.id}>
              {(picture) => (
                <li class="card-picture">
                  <Thumbnail
                    picture={picture()}
                    open={(url) => setShown({ id: picture().id, url, name: picture().name })}
                  />
                  <Show when={props.writable}>
                    <button
                      type="button"
                      class="board-icon-button card-picture-remove"
                      aria-label={`Remove ${picture().name}`}
                      title="Remove picture"
                      disabled={!props.editable}
                      onClick={() => quietly(props.save)({ action: "detach", text: picture().id })}
                    >
                      <Icon slot="cross" />
                    </button>
                  </Show>
                </li>
              )}
            </For>
          </ul>
        </Show>
        <Show when={props.writable}>
          <button
            type="button"
            class="card-add-link"
            disabled={!props.editable}
            onClick={() => picker.click()}
            title="Or paste (Ctrl+V) or drop a picture anywhere on the card"
          >
            <Icon slot="add" /> Add picture
          </button>
          <input ref={picker} type="file" accept={PICTURE_TYPES.join(",")} multiple hidden onChange={pick} />
        </Show>
        <Show when={shown()}>
          {(picture) => (
            <PictureViewer id={picture().id} url={picture().url} name={picture().name} close={() => setShown(null)} />
          )}
        </Show>
      </section>
    </Show>
  );
}

function Thumbnail(props: { picture: BoardAttachment; open: (url: string) => void }): JSX.Element {
  const app = useApp();
  const [url, setUrl] = createSignal<string>();
  const [failed, setFailed] = createSignal(false);
  onSettled(() => {
    let live = true;
    const hold = app.services.boards.picture(props.picture.id);
    hold.url.then(
      (value) => {
        if (live) setUrl(value);
      },
      () => {
        if (live) setFailed(true);
      },
    );
    return () => {
      live = false;
      hold.release();
    };
  });
  const title = () => `${props.picture.name} · ${Math.max(1, Math.round(Number(props.picture.size) / 1024))} KiB`;
  return (
    <button
      type="button"
      class="card-picture-open"
      title={title()}
      aria-label={`Open ${props.picture.name}`}
      disabled={!url()}
      onClick={() => {
        const value = url();
        if (value) props.open(value);
      }}
    >
      <Show when={url()} fallback={<span class="card-picture-status">{failed() ? "Unavailable" : "Loading…"}</span>}>
        {(value) => <img src={value()} alt={props.picture.name} loading="lazy" />}
      </Show>
    </button>
  );
}

/** The picture at full size over the card; a click or Escape closes it. */
function PictureViewer(props: { id: string; url: string; name: string; close: () => void }): JSX.Element {
  const app = useApp();
  // Keep the URL valid even if the thumbnail that opened it goes away meanwhile.
  onSettled(() => {
    const hold = app.services.boards.picture(props.id);
    return () => hold.release();
  });
  return (
    <div
      class="card-picture-viewer"
      role="dialog"
      aria-label={props.name}
      tabindex="-1"
      ref={(element) => queueMicrotask(() => element.focus())}
      onClick={props.close}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        // The card window closes on Escape unless the key is already handled.
        event.preventDefault();
        props.close();
      }}
    >
      <img src={props.url} alt={props.name} />
    </div>
  );
}
