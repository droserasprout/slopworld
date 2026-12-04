//! Task reader (mod `TaskDetailView` with `BoardView.TaskFeed`): direction and status,
//! the feed of a linked board card or of the task alone, and the task's actions.
//! Task entries removed from a feed stay hidden through the shared preference
//! `taskFeedDismissals` (mod `TaskFeedDismissals`, kept in the save).

import { createEffect, createMemo, createSignal, onSettled, Show } from "solid-js";
import { useApp, type AppContext } from "../../app/context";
import type { BoardChange } from "../../app/services/boards";
import { taskCanCancel, taskDirection, taskIncoming, taskIsClosed, taskStatus } from "../../app/services/tasks";
import { writeClipboard } from "../../platform/clipboard";
import { formatLocal } from "../../platform/locale";
import type { BoardCard, ProjectBoard, Task } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Select, TextInput } from "../../ui/kit/Fields";
import { fail } from "../../ui/kit/failure";
import { openMenuUnder, type MenuItem } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition, ViewProps } from "../registry";
import { ConversationFeed, type ConversationEntry } from "./ConversationFeed";
import { buildFeed, FEED_FILTERS, senderLabel, type FeedFilter, type FeedItem } from "./feed";
import { cancelTasks, removeTasks, statusItems } from "./taskActions";
import "./tasks.css";
import { Icon } from "../../ui/kit/Icon";

const DISMISSALS = "taskFeedDismissals";

function dismissals(app: AppContext): ReadonlySet<string> {
  const saved = app.services.preferences.layers.get().shared[DISMISSALS];
  return new Set(Array.isArray(saved) ? saved.filter((key): key is string => typeof key === "string") : []);
}

function dismiss(app: AppContext, key: string): void {
  app.services.preferences.set("shared", DISMISSALS, [...dismissals(app), key]);
}

/** The text Copy task text puts on the clipboard (`TaskDetailView.DialogueText`). */
export function dialogueText(task: Task, stamp: (timeMs: number) => string): string {
  const messages = [`Message from ${senderLabel(task.from)}  ·  ${stamp(Number(task.createdMs))}`, task.body ?? ""];
  for (const update of task.history) {
    messages.push(`${taskStatus(update.status)}  ·  Message from ${senderLabel(update.sender)}  ·  ${stamp(Number(update.timestampMs))}`);
    if (update.note) messages.push(update.note);
  }
  if (!task.history.length && task.note) {
    messages.push(`Message from ${senderLabel(task.to)}  ·  ${stamp(Number(task.updatedMs))}`, task.note);
  }
  return messages.join("\n\n");
}

interface LinkedCard {
  readonly board: ProjectBoard;
  readonly card: BoardCard;
}

function TaskDetail(props: ViewProps) {
  const app = useApp();
  const { tasks, boards, preferences } = app.services;
  const feed = useValue(tasks.feed.value);
  const catalog = useValue(boards.catalog.value);
  const layers = useValue(preferences.layers);
  const busy = useValue(boards.busy);
  const [filter, setFilter] = createSignal<FeedFilter>("All");
  const [cardId, setCardId] = createSignal<string>();
  const [comment, setComment] = createSignal("");
  const [error, setError] = createSignal<string | null>(null);
  const [now, setNow] = createSignal(Date.now());

  onSettled(() => {
    const release = tasks.retain();
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => { clearInterval(timer); release(); };
  });
  createEffect(() => props.visible(), (visible) => visible ? boards.watch() : undefined);

  const id = () => props.pane.props.id ?? "";
  const task = () => feed()?.find((each) => each.id === id());
  const linked = createMemo<LinkedCard[]>(() => (catalog()?.boards ?? []).flatMap((board) =>
    board.columns.flatMap((column) => column.cards)
      .filter((card) => card.links.some((link) => link.kind === "task" && link.target === id()))
      .map((card) => ({ board, card }))));
  const selected = () => linked().find(({ card }) => card.id === cardId()) ?? linked()[0];
  const writable = () => !!selected() && !selected()!.board.archived && !!catalog()?.canWrite;
  const admin = () => !!catalog()?.canAdmin;

  const save = (body: BoardChange, done?: () => void) => {
    setError(null);
    void boards.edit(body).then(done, (failure) => setError(describeError(failure)));
  };

  const items = createMemo<FeedItem[]>(() => {
    const current = task();
    if (!current) return [];
    const hidden = (layers(), dismissals(app));
    const link = selected();
    // A card feed shows every task the card links; a lone task shows itself.
    const shown = link
      ? (feed() ?? []).filter((each) => link.card.links.some((l) => l.kind === "task" && l.target === each.id))
      : [current];
    return buildFeed(link?.card ?? null, shown, filter()).filter((item) => !item.taskEntryKey || !hidden.has(item.taskEntryKey));
  });

  const entryMenu = (item: FeedItem): ((anchor: HTMLElement) => void) | undefined => {
    const link = selected();
    if (item.entry) {
      if (!link || !admin() || !writable()) return undefined;
      const ids = { board: link.board.id, card: link.card.id };
      return (anchor) => {
        const menu: MenuItem[] = [];
        if (!item.activity) {
          menu.push({ label: "Edit comment", run: () => editComment(link, item) });
        }
        menu.push({
          label: item.activity ? "Delete activity" : "Delete comment",
          run: () => save({ ...ids, action: item.activity ? "remove-activity" : "remove-comment", text: String(item.entry!.id) }),
        });
        openMenuUnder(anchor, menu);
      };
    }
    const key = item.taskEntryKey;
    return key ? (anchor) => openMenuUnder(anchor, [{ label: "Remove from feed", run: () => dismiss(app, key) }]) : undefined;
  };

  const [editing, setEditing] = createSignal<bigint | null>(null);
  const editComment = (_link: LinkedCard, item: FeedItem) => {
    setEditing(item.entry!.id);
    setComment(item.entry!.text);
  };
  const post = () => {
    const link = selected();
    const text = comment();
    if (!link || !text.trim() || !writable() || busy()) return;
    const entry = editing();
    save(entry === null
      ? { board: link.board.id, card: link.card.id, action: "comment", text }
      : { board: link.board.id, card: link.card.id, action: "edit-comment", entryId: entry, text },
    () => {
      if (comment() !== text) return;
      setComment("");
      setEditing(null);
    });
  };

  const entries = (): ConversationEntry[] => items().map((item, index) => ({
    key: item.taskEntryKey ?? `${item.activity ? "activity" : "comment"}:${item.entry?.id ?? index}`,
    message: item.message,
    menu: entryMenu(item),
  }));

  const stamp = (timeMs: number) => timeMs <= 0 ? "unknown time" : formatLocal(new Date(timeMs), layers().device);
  const close = () => app.workspace.close(props.pane.id);
  const cardLabel = (card: BoardCard) => `${card.key} · ${card.title}`;

  return (
    <section class="task-reader" aria-label={`Task ${id()}`}>
      <div class="task-reader-band">
        <h2>Task {id()}</h2>
        <Show when={task()} fallback={<>
          <p class="task-reader-line">{feed() ? "This task is no longer available." : "Loading…"}</p>
          <footer class="task-reader-foot"><span class="spacer" /><Button kind="plain" onClick={close}>Close</Button></footer>
        </>}>
          {(current) => <>
            <p class="task-reader-line">{taskDirection(current())} · {taskStatus(current().status)}</p>
            <Show when={selected()}>
              {(link) => (
                <div class="task-reader-row">
                  <Show when={linked().length > 1} fallback={<span>{cardLabel(link().card)}</span>}>
                    <Select value={() => link().card.id} onChange={(next) => { setCardId(next); setEditing(null); setComment(""); }}
                      options={linked().map(({ card }) => ({ value: card.id, label: cardLabel(card) }))} />
                  </Show>
                  <Button onClick={() => app.workspace.open("board", { board: link().board.id, card: link().card.id }, { reuseBy: [] })}>
                    Open card
                  </Button>
                </div>
              )}
            </Show>
            <Show when={error()}>{(message) => <p class="task-reader-line danger" role="alert">{message()}</p>}</Show>
            <div class="task-feed">
              <div class="task-feed-head">
                <span>Feed</span>
                <span class="task-feed-filter"><Select value={filter} onChange={setFilter} options={FEED_FILTERS.map((value) => ({ value, label: value }))} /></span>
              </div>
              <Show when={selected() && writable()}>
                <div class="task-reader-row">
                  <TextInput label="Comment" value={comment()} placeholder="Write a comment…" onInput={setComment} onEnter={post} />
                  <Button disabled={busy() || !comment().trim()} onClick={post}>{editing() === null ? "Post" : "Save"}</Button>
                  <Show when={editing() !== null}>
                    <Button kind="plain" title="Stop editing" onClick={() => { setEditing(null); setComment(""); }}><Icon slot="cross" /></Button>
                  </Show>
                </div>
              </Show>
              <Show when={entries().length} fallback={<p class="task-reader-line">No entries in this feed.</p>}>
                <ConversationFeed entries={entries()} now={now()} />
              </Show>
            </div>
            <footer class="task-reader-foot">
              <Button kind="plain" onClick={() => void writeClipboard(app.hub.transport.kind, "clipboard", dialogueText(current(), stamp))
                .catch((failure) => fail("Copy task text", failure))}>Copy task text</Button>
              <Show when={taskIncoming(current()) && !taskIsClosed(current())}>
                <Button onClick={(event) => openMenuUnder(event.currentTarget, statusItems(app, current()))}>Change status</Button>
              </Show>
              <Show when={taskCanCancel(current())} fallback={
                <Show when={taskIsClosed(current())}>
                  <Button kind="danger" onClick={() => removeTasks(app, [current()])}>Remove</Button>
                </Show>
              }>
                <Button kind="danger" onClick={() => cancelTasks(app, [current()])}>Cancel</Button>
              </Show>
              <span class="spacer" />
              <Button kind="plain" onClick={close}>Close</Button>
            </footer>
          </>}
        </Show>
      </div>
    </section>
  );
}

export const taskView: ViewDefinition = {
  id: "task",
  title: (props) => `Task ${props.id ?? ""}`,
  icon: "check",
  component: (props) => <TaskDetail {...props} />,
};
