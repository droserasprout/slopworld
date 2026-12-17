//! Task reader: direction and status,
//! the feed of a linked board card or of the task alone, and the task's actions.
//! Task entries removed from a feed stay hidden through the shared preference
//! `taskFeedDismissals`.

import { createEffect, createMemo, createSignal, Show } from "solid-js";
import { useApp } from "../../app/context";
import {
  taskCanCancel,
  taskDirection,
  taskGateLabel,
  taskIncoming,
  taskIsClosed,
  taskStatus,
} from "../../app/services/tasks";
import { writeClipboard } from "../../platform/clipboard";
import { formatLocal } from "../../platform/locale";
import type { BoardCard, BoardCatalog, ProjectBoard, Task } from "../../protocol/gen/slopworld_pb";
import { Button } from "../../ui/kit/Fields";
import { fail } from "../../ui/kit/failure";
import { openMenuUnder } from "../../ui/kit/overlay";
import { Selector } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition, ViewProps } from "../registry";
import { CardFeed } from "./CardFeed";
import { senderLabel } from "./feed";
import { useFullTasks } from "./fullTasks";
import { cancelTasks, removeTasks, statusItems } from "./taskActions";
import "./tasks.css";

/** The text Copy task text puts on the clipboard. */
export function dialogueText(task: Task, stamp: (timeMs: number) => string): string {
  const messages = [`Message from ${senderLabel(task.from)}  ·  ${stamp(Number(task.createdMs))}`, task.body ?? ""];
  for (const update of task.history) {
    messages.push(
      `${taskStatus(update.status)}  ·  Message from ${senderLabel(update.sender)}  ·  ${stamp(Number(update.timestampMs))}`,
    );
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
  const [catalog, setCatalog] = createSignal<BoardCatalog | null>(null);
  const layers = useValue(preferences.layers);
  const [cardId, setCardId] = createSignal<string>();
  const [error, setError] = createSignal<string | null>(null);

  // A hidden reader (stacked behind another pane) holds no poll and reads nothing.
  createEffect(
    () => props.visible(),
    (visible) => (visible ? tasks.retain() : undefined),
  );
  const id = () => props.pane.props.id ?? "";
  createEffect(
    () => ({ visible: props.visible(), task: id() }),
    ({ visible, task }) => {
      if (!visible || !task) return;
      const watched = boards.watchTask(task);
      setCatalog(() => watched.value.get());
      const off = watched.value.subscribe((next) => setCatalog(() => next));
      return () => {
        off();
        watched.release();
      };
    },
  );
  const task = () => feed()?.find((each) => each.id === id());
  const linked = createMemo<LinkedCard[]>(() =>
    (catalog()?.boards ?? []).flatMap((board) =>
      board.columns
        .flatMap((column) => column.cards)
        .filter((card) => card.links.some((link) => link.kind === "task" && link.target === id()))
        .map((card) => ({ board, card })),
    ),
  );
  const selected = () => linked().find(({ card }) => card.id === cardId()) ?? linked()[0];
  const writable = () => !!selected() && !selected()!.board.archived && !!catalog()?.canWrite;
  // A card feed shows every task the card links; a lone task shows itself.
  const shownIds = (): string[] => {
    const link = selected();
    if (!link) return [id()];
    return link.card.links.filter((l) => l.kind === "task").map((l) => l.target);
  };
  // The feed holds list rows; the reader shows each task whole.
  const shown = useFullTasks(app, shownIds, props.visible);

  const stamp = (timeMs: number) => (timeMs <= 0 ? "unknown time" : formatLocal(new Date(timeMs), layers().device));
  // The feed row holds a cut body without notes, so Copy waits for the whole read.
  const wholeOf = (current: Task) => shown().find((each) => each.id === current.id);
  const copyText = (whole: Task) => {
    void writeClipboard(app.hub.transport.kind, "clipboard", dialogueText(whole, stamp)).catch((failure) =>
      fail("Copy task text", failure),
    );
  };
  const close = () => app.workspace.close(props.pane.id);
  const cardLabel = (card: BoardCard) => `${card.key} · ${card.title}`;

  return (
    <section class="task-reader" aria-label={`Task ${id()}`}>
      <div class="task-reader-band">
        <h2>Task {id()}</h2>
        <Show
          when={task()}
          fallback={
            <>
              <p class="task-reader-line">{feed() ? "This task is no longer available." : "Loading…"}</p>
              <footer class="task-reader-foot">
                <span class="spacer" />
                <Button kind="plain" onClick={close}>
                  Close
                </Button>
              </footer>
            </>
          }
        >
          {(current) => (
            <>
              <p class="task-reader-line">
                {taskDirection(current())} · {taskStatus(current().status)}
                <Show when={taskGateLabel(current())}>{(gate) => <> · {gate()}</>}</Show>
              </p>
              <Show when={selected()}>
                {(link) => (
                  <div class="task-reader-row">
                    <Show when={linked().length > 1} fallback={<span>{cardLabel(link().card)}</span>}>
                      <Selector
                        value={() => link().card.id}
                        onChange={setCardId}
                        options={linked().map(({ card }) => ({ value: card.id, label: cardLabel(card) }))}
                      />
                    </Show>
                    <Button
                      onClick={() =>
                        app.workspace.open("board", { board: link().board.id, card: link().card.id }, { reuseBy: [] })
                      }
                    >
                      Open card
                    </Button>
                  </div>
                )}
              </Show>
              <Show when={error()}>
                {(message) => (
                  <p class="task-reader-line danger" role="alert">
                    {message()}
                  </p>
                )}
              </Show>
              <Show when={selected()?.card.id ?? id()} keyed>
                {(_key) => (
                  <CardFeed
                    board={selected()?.board}
                    card={selected()?.card}
                    tasks={shown()}
                    writable={writable()}
                    admin={!!catalog()?.canAdmin}
                    onError={setError}
                  />
                )}
              </Show>
              <footer class="task-reader-foot">
                <Button
                  kind="plain"
                  disabled={!wholeOf(current())}
                  onClick={() => {
                    const whole = wholeOf(current());
                    if (whole) copyText(whole);
                  }}
                >
                  Copy task text
                </Button>
                <Show when={taskIncoming(current()) && !taskIsClosed(current())}>
                  <Button onClick={(event) => openMenuUnder(event.currentTarget, statusItems(app, current()))}>
                    Change status
                  </Button>
                </Show>
                <Show
                  when={taskCanCancel(current())}
                  fallback={
                    <Show when={taskIsClosed(current())}>
                      <Button kind="danger" onClick={() => removeTasks(app, [current()])}>
                        Remove
                      </Button>
                    </Show>
                  }
                >
                  <Button kind="danger" onClick={() => cancelTasks(app, [current()])}>
                    Cancel
                  </Button>
                </Show>
                <span class="spacer" />
                <Button kind="plain" onClick={close}>
                  Close
                </Button>
              </footer>
            </>
          )}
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
