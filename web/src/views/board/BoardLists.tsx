//! The board's lists, drawn as Trello-style lists: a header
//! you drag to reorder, click to rename and open a ⋯ menu on; cards with their key,
//! title and badges, dragged between and within lists with a placeholder where they
//! would land; "Add a card" at the foot of each list and "Add another list" after
//! the last one. `BoardDrag` owns the gesture; this component renders it.

import type { JSX } from "@solidjs/web";
import { createMemo, createSignal, For, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import type { BoardChange } from "../../app/services/boards";
import { HOST } from "../../app/services/tasks";
import type { BoardCard, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { AgentFace } from "../../ui/faces/AgentFace";
import { faceSeed } from "../../ui/faces/face";
import { HostFace } from "../../ui/faces/HostFace";
import { Icon } from "../../ui/kit/Icon";
import { confirmAction, openMenuUnder } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { BoardIconButton } from "./BoardIconButton";
import type { BoardDrag, DragState } from "./boardDrag";
import {
  assigneeLabel,
  type ColumnView,
  checklistProgress,
  columnRoleItems,
  initials,
  labelHue,
  priorityLabel,
  roleLabel,
} from "./boardModel";
import { quietly } from "./cardActions";

export function BoardLists(props: {
  board: ProjectBoard;
  columns: readonly ColumnView[];
  writable: boolean;
  admin: boolean;
  busy: boolean;
  drag: BoardDrag;
  edit: (body: BoardChange) => Promise<void>;
  /** Open a card's right-click menu at the pointer. */
  cardMenu: (event: MouseEvent, card: BoardCard) => void;
  /** Enter or Space on a focused card: open it, or with Ctrl toggle it in the selection. */
  activate: (card: string, toggle: boolean) => void;
  /** Cards picked with Ctrl-click. */
  selected: ReadonlySet<string>;
  ref: (element: HTMLElement) => void;
}): JSX.Element {
  const drag = useValue(props.drag.state);
  const [adding, setAdding] = createSignal<string | null>(null);
  const [renaming, setRenaming] = createSignal<string | null>(null);
  const [addingList, setAddingList] = createSignal(false);
  const save = (body: BoardChange) => props.edit({ board: props.board.id, ...body });

  // The dragged list leaves its slot; a placeholder of its width marks where it lands.
  const columns = createMemo(() => {
    const state = drag();
    if (state?.kind !== "column") return props.columns;
    const rest = props.columns.filter((column) => column.id !== state.id);
    return state.before === null ? rest : withPlaceholder(rest, state.before);
  });

  const columnMenu = (anchor: HTMLElement, column: ColumnView) =>
    openMenuUnder(anchor, [
      { label: "Rename list…", run: () => setRenaming(column.id) },
      {
        label: "Role",
        detail: column.role ? roleLabel(column.role) : undefined,
        disabled: !props.admin || props.busy,
        tip: !props.admin ? "Needs board admin access." : "What land and agent briefings treat this list as.",
        children: () =>
          columnRoleItems(column, props.columns, (role) =>
            quietly(save)({ action: "set-column-role", column: column.id, text: role }),
          ),
      },
      {
        label: "Archive all cards…",
        disabled: props.busy || column.total === 0,
        tip: column.total === 0 ? "The list has no cards." : undefined,
        run: () =>
          confirmAction(
            "Archive list",
            `Archive all ${column.total} cards in ${column.name}? Restore them from Archived.`,
            "Archive cards",
            () => quietly(save)({ action: "archive-column", column: column.id }),
          ),
      },
      {
        label: "Remove empty list",
        disabled: !props.admin || column.total > 0,
        tip: !props.admin
          ? "Needs board admin access."
          : column.total > 0
            ? "Move or delete its cards first."
            : undefined,
        run: () => quietly(save)({ action: "remove-column", column: column.id }),
      },
    ]);

  return (
    <div class={["board-lists", { dragging: !!drag() }]} ref={props.ref} aria-label="Board lists">
      <For each={columns()} keyed={(item) => item?.id ?? "\0placeholder"}>
        {(item) => (
          <Show when={item()} fallback={<ListPlaceholder state={drag()!} />}>
            {(column) => (
              <List
                column={column()}
                writable={props.writable}
                busy={props.busy}
                drag={props.drag}
                state={drag()}
                adding={adding() === column().id}
                renaming={renaming() === column().id}
                setAdding={(open) => setAdding(open ? column().id : null)}
                stopRenaming={() => setRenaming(null)}
                startRenaming={() => setRenaming(column().id)}
                menu={(anchor) => columnMenu(anchor, column())}
                cardMenu={props.cardMenu}
                activate={props.activate}
                selected={props.selected}
                save={save}
              />
            )}
          </Show>
        )}
      </For>
      <Show when={props.writable}>
        <div class="board-list board-list-add">
          <Show
            when={addingList()}
            fallback={
              <button type="button" class="board-add-list" disabled={props.busy} onClick={() => setAddingList(true)}>
                <Icon slot="add" /> Add another list
              </button>
            }
          >
            <InlineEntry
              placeholder="List name"
              submit="Add list"
              keepOpen
              save={(text) => save({ action: "add-column", text })}
              close={() => setAddingList(false)}
            />
          </Show>
        </div>
      </Show>
      <Show when={drag()}>{(state) => <DragGhost state={state()} columns={props.columns} />}</Show>
    </div>
  );
}

function List(props: {
  column: ColumnView;
  writable: boolean;
  busy: boolean;
  drag: BoardDrag;
  state: DragState | null;
  adding: boolean;
  renaming: boolean;
  setAdding: (open: boolean) => void;
  startRenaming: () => void;
  stopRenaming: () => void;
  menu: (anchor: HTMLElement) => void;
  cardMenu: (event: MouseEvent, card: BoardCard) => void;
  activate: (card: string, toggle: boolean) => void;
  selected: ReadonlySet<string>;
  save: (body: BoardChange) => Promise<void>;
}): JSX.Element {
  // The dragged card leaves its slot; a placeholder marks where it would land here.
  const cards = createMemo(() => {
    const state = props.state;
    if (state?.kind !== "card") return props.column.cards;
    const rest = props.column.cards.filter((card) => !state.group.includes(card.id));
    return state.column !== props.column.id || state.before === null ? rest : withPlaceholder(rest, state.before);
  });
  const filtered = () => props.column.cards.length !== props.column.total;
  let header!: HTMLElement;
  return (
    <section class="board-list" data-column={props.column.id} aria-label={props.column.name}>
      <header
        class="board-list-head"
        ref={header}
        onPointerDown={(event) => {
          if ((event.target as Element).closest("button, input")) return;
          props.drag.press(event, "column", props.column.id, header.parentElement!, props.writable && !props.busy);
        }}
      >
        <Show
          when={props.renaming}
          fallback={
            <h3
              class="board-list-title"
              title={props.writable ? "Click to rename" : undefined}
              onClick={() => {
                if (props.writable && !props.drag.suppressClick()) props.startRenaming();
              }}
            >
              {props.column.name}
            </h3>
          }
        >
          <InlineEntry
            initial={props.column.name}
            placeholder="List name"
            compact
            save={(text) =>
              text === props.column.name
                ? Promise.resolve()
                : props.save({ action: "rename-column", column: props.column.id, text })
            }
            close={props.stopRenaming}
          />
        </Show>
        <Show when={props.column.role}>
          <span class="board-role-chip" title="This list's role: what land and agent briefings treat it as">
            {roleLabel(props.column.role)}
          </span>
        </Show>
        <span
          class="board-list-count"
          title={filtered() ? `${props.column.cards.length} of ${props.column.total} cards match` : undefined}
        >
          {filtered() ? `${props.column.cards.length}/${props.column.total}` : props.column.total}
        </span>
        <Show when={props.writable}>
          <button
            type="button"
            class="board-icon-button"
            aria-label={`List actions for ${props.column.name}`}
            aria-haspopup="menu"
            onClick={(event) => props.menu(event.currentTarget)}
          >
            <Icon slot="ellipsis" />
          </button>
        </Show>
      </header>
      <ol class="board-cards" data-cards>
        <For each={cards()} keyed={(item) => item?.id ?? "\0placeholder"}>
          {(item) => (
            <Show
              when={item()}
              fallback={<li class="board-card-placeholder" style={{ height: `${props.state?.height ?? 40}px` }} />}
            >
              {(card) => (
                <CardTile
                  card={card()}
                  draggable={props.writable && !props.busy}
                  drag={props.drag}
                  menu={props.cardMenu}
                  activate={props.activate}
                  selected={props.selected.has(card().id)}
                />
              )}
            </Show>
          )}
        </For>
      </ol>
      <Show when={props.writable}>
        <footer class="board-list-foot">
          <Show
            when={props.adding}
            fallback={
              <button type="button" class="board-add-card" disabled={props.busy} onClick={() => props.setAdding(true)}>
                <Icon slot="add" /> Add a card
              </button>
            }
          >
            <InlineEntry
              placeholder="Enter a title for this card…"
              submit="Add card"
              multiline
              keepOpen
              save={(text) => props.save({ action: "add-card", column: props.column.id, text })}
              close={() => props.setAdding(false)}
            />
          </Show>
        </footer>
      </Show>
    </section>
  );
}

/** A card on its list: key, title, and badges for comments, links and the assignee. */
function CardTile(props: {
  card: BoardCard;
  draggable: boolean;
  drag?: BoardDrag;
  menu?: (event: MouseEvent, card: BoardCard) => void;
  activate?: (card: string, toggle: boolean) => void;
  selected?: boolean;
  ghost?: boolean;
}): JSX.Element {
  let element!: HTMLLIElement;
  // Catalog cards are summaries: they count their comments without carrying them.
  const comments = () => Number(props.card.commentCount);
  const links = () => props.card.links.length;
  const checklist = () => checklistProgress(props.card);
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  const hostPicture = useValue(app.services.hostAvatar.url);
  return (
    <li
      ref={element}
      class={["board-card", { ghost: props.ghost, selected: props.selected }]}
      data-card={props.ghost ? undefined : props.card.id}
      tabindex={props.ghost ? undefined : 0}
      role={props.ghost ? undefined : "button"}
      aria-label={props.ghost ? undefined : `${props.card.key} ${props.card.title}`}
      aria-pressed={props.ghost ? undefined : props.selected ? "true" : "false"}
      onPointerDown={(event) => props.drag?.press(event, "card", props.card.id, element, props.draggable)}
      onContextMenu={(event) => props.menu?.(event, props.card)}
      onKeyDown={(event) => {
        if (event.key !== "Enter" && event.key !== " ") return;
        event.preventDefault();
        // Ctrl+Enter or Ctrl+Space picks the card like Ctrl-click.
        props.activate?.(props.card.id, event.ctrlKey || event.metaKey);
      }}
    >
      <Show when={props.card.labels.length}>
        <span class="board-card-labels">
          <For each={props.card.labels}>
            {(label) => (
              <span class="board-label" style={{ "--label-hue": labelHue(label) }}>
                {label}
              </span>
            )}
          </For>
        </span>
      </Show>
      <span class="board-card-key">{props.card.key}</span>
      <span class="board-card-title">{props.card.title}</span>
      <Show
        when={
          comments() ||
          links() ||
          props.card.assignee ||
          props.card.description ||
          props.card.priority ||
          checklist().total
        }
      >
        <span class="board-card-badges">
          <Show when={props.card.priority}>
            <span
              class={`board-priority priority-${props.card.priority}`}
              title={`${priorityLabel(props.card.priority)} priority`}
            >
              {priorityLabel(props.card.priority)}
            </span>
          </Show>
          <Show when={checklist().total}>
            <span
              class={["board-badge", { complete: checklist().done === checklist().total }]}
              title={`${checklist().done} of ${checklist().total} checklist items done`}
            >
              <Icon slot="check" />
              {checklist().done}/{checklist().total}
            </span>
          </Show>
          <Show when={props.card.description}>
            <span class="board-badge" title="This card has a description">
              <Icon slot="description" />
            </span>
          </Show>
          <Show when={comments()}>
            <span class="board-badge" title={`${comments()} comment${comments() === 1 ? "" : "s"}`}>
              <Icon slot="comment" />
              {comments()}
            </span>
          </Show>
          <Show when={links()}>
            <span class="board-badge" title={`${links()} link${links() === 1 ? "" : "s"}`}>
              <Icon slot="link" />
              {links()}
            </span>
          </Show>
          <Show when={props.card.assignee}>
            <span
              class={["board-avatar", { face: props.card.assignee !== HOST || !!hostPicture() }]}
              title={`Assigned to ${assigneeLabel(props.card.assignee)}`}
            >
              <Show
                when={props.card.assignee !== HOST}
                fallback={<HostFace fallback={initials(props.card.assignee)} />}
              >
                <AgentFace seed={faceSeed(sessions(), props.card.assignee)} />
              </Show>
            </span>
          </Show>
        </span>
      </Show>
    </li>
  );
}

/** `items` with `null` (the drop placeholder) before `before`, or last when it is empty or gone. */
function withPlaceholder<T extends { readonly id: string }>(items: readonly T[], before: string): (T | null)[] {
  const found = before ? items.findIndex((item) => item.id === before) : -1;
  const at = found < 0 ? items.length : found;
  return [...items.slice(0, at), null, ...items.slice(at)];
}

function ListPlaceholder(props: { state: DragState }): JSX.Element {
  return <div class="board-list board-list-placeholder" style={{ width: `${props.state.width}px` }} />;
}

/** The dragged card or list, following the pointer. */
function DragGhost(props: { state: DragState; columns: readonly ColumnView[] }): JSX.Element {
  const card = () =>
    props.state.kind === "card"
      ? props.columns.flatMap((column) => column.cards).find((each) => each.id === props.state.id)
      : undefined;
  const column = () =>
    props.state.kind === "column" ? props.columns.find((each) => each.id === props.state.id) : undefined;
  return (
    <div
      class="board-ghost"
      aria-hidden="true"
      style={{
        left: `${props.state.x - props.state.offsetX}px`,
        top: `${props.state.y - props.state.offsetY}px`,
        width: `${props.state.width}px`,
      }}
    >
      <Show when={card()}>
        {(each) => (
          <>
            <ol class="board-cards">
              <CardTile card={each()} draggable={false} ghost />
            </ol>
            <Show when={props.state.group.length > 1}>
              <span class="board-ghost-count">{props.state.group.length} cards</span>
            </Show>
          </>
        )}
      </Show>
      <Show when={column()}>
        {(each) => (
          <section class="board-list">
            <header class="board-list-head">
              <h3 class="board-list-title">{each().name}</h3>
              <span class="board-list-count">{each().total}</span>
            </header>
            <ol class="board-cards">
              <For each={each().cards.slice(0, 6)} keyed={(item) => item.id}>
                {(item) => <CardTile card={item()} draggable={false} ghost />}
              </For>
            </ol>
          </section>
        )}
      </Show>
    </div>
  );
}

/**
 * A one-field editor that saves on Enter (Shift+Enter is a newline when multiline),
 * closes on Escape, and with `keepOpen` clears for the next entry instead of closing.
 */
export function InlineEntry(props: {
  initial?: string;
  placeholder: string;
  submit?: string;
  multiline?: boolean;
  compact?: boolean;
  keepOpen?: boolean;
  save: (text: string) => Promise<void>;
  close: () => void;
}): JSX.Element {
  // The text starts from `initial` once: a rename elsewhere must not replace what is typed.
  const [text, setText] = createSignal(untrack(() => props.initial) ?? "");
  const [busy, setBusy] = createSignal(false);
  let field!: HTMLInputElement | HTMLTextAreaElement;
  // Escape discards: Chromium blurs the field as Escape's close removes it, which must not save.
  let closing = false;
  // The field stays live while a save runs, so the next title or Escape is never lost.
  const commit = async () => {
    const typed = text();
    const value = typed.trim();
    if (busy()) return;
    if (!value) {
      props.close();
      return;
    }
    setBusy(true);
    try {
      await props.save(value);
      if (!props.keepOpen) props.close();
      else if (text() === typed) {
        setText("");
        field.value = "";
      }
    } catch {
      // The board shows the error; keep the text so it can be retried.
    } finally {
      setBusy(false);
    }
  };
  const keys = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      closing = true;
      props.close();
    } else if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      void commit();
    }
  };
  const attach = (element: HTMLInputElement | HTMLTextAreaElement) => {
    field = element;
    queueMicrotask(() => {
      element.focus();
      element.select();
    });
  };
  // Without a submit button the field saves when it loses focus, like a title in place.
  const blur = () => {
    if (!props.submit && !busy() && !closing) void commit();
  };
  return (
    <div class={["board-entry", { compact: props.compact }]}>
      <Show
        when={props.multiline}
        fallback={
          <input
            ref={attach}
            class="input"
            value={text()}
            placeholder={props.placeholder}
            aria-label={props.placeholder}
            onInput={(event) => setText(event.currentTarget.value)}
            onKeyDown={keys}
            onBlur={blur}
          />
        }
      >
        <textarea
          ref={attach}
          class="input board-entry-text"
          rows={3}
          value={text()}
          placeholder={props.placeholder}
          aria-label={props.placeholder}
          onInput={(event) => setText(event.currentTarget.value)}
          onKeyDown={keys}
        />
      </Show>
      <Show when={props.submit}>
        <div class="board-entry-actions">
          <button type="button" class="btn primary" disabled={busy() || !text().trim()} onClick={() => void commit()}>
            {props.submit}
          </button>
          <BoardIconButton label="Cancel" onClick={props.close} />
        </div>
      </Show>
    </div>
  );
}
