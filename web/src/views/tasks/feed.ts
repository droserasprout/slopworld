//! Feed entries for a task or a board card: card comments, card
//! moves, then each task's body and status updates, newest first. The task reader
//! and the board both render these through `ConversationFeed`.

import { taskStatus } from "../../app/services/tasks";
import type { BoardCard, BoardComment, Task } from "../../protocol/gen/slopworld_pb";

export type FeedFilter = "All" | "Comments" | "Status changes";
export const FEED_FILTERS: readonly FeedFilter[] = ["All", "Comments", "Status changes"];

export interface FeedMessage {
  readonly body: string;
  readonly sender: string;
  readonly timeMs: number;
  /** null: "Message from"; "": no prefix; otherwise `status  ·  `. */
  readonly status: string | null;
}

export interface FeedItem {
  readonly message: FeedMessage;
  /** A board comment or activity entry. */
  readonly entry?: BoardComment;
  readonly activity?: boolean;
  /** Task entries are dismissed locally by this key (`taskFeedDismissals`). */
  readonly taskEntryKey?: string;
}

export function buildFeed(card: BoardCard | null, tasks: readonly Task[], filter: FeedFilter): FeedItem[] {
  // A stable sort keeps the generation order among equal timestamps, as LINQ does.
  return [...items(card, tasks, filter)].sort((a, b) => b.message.timeMs - a.message.timeMs);
}

function* items(card: BoardCard | null, tasks: readonly Task[], filter: FeedFilter): Generator<FeedItem> {
  if (card && filter !== "Status changes") {
    for (const comment of [...card.comments].reverse()) {
      yield {
        entry: comment,
        message: { body: comment.text, sender: comment.author, timeMs: Number(comment.timestampMs), status: "" },
      };
    }
  }
  if (filter === "Comments") return;
  if (card) yield* [...moves(card)].reverse();
  for (const task of tasks) {
    const prefix = `Task ${task.id}`;
    let previous = "queued";
    let lastNote: string | undefined;
    const updates: FeedItem[] = [];
    task.history.forEach((update, index) => {
      const status = taskStatus(update.status);
      const note = update.note?.trim();
      // Repeated statuses with no new note add nothing.
      if (status === previous && (!note || note === lastNote)) return;
      updates.push({
        taskEntryKey: `${task.id}/update/${update.timestampMs}/${index}`,
        message: {
          body: update.note ?? "",
          sender: update.sender,
          timeMs: Number(update.timestampMs),
          status: `${prefix} · ${status}`,
        },
      });
      previous = status;
      lastNote = note;
    });
    yield* updates.reverse();
    const status = taskStatus(task.status);
    if (!task.history.length && (status !== "queued" || task.note?.trim())) {
      yield {
        taskEntryKey: `${task.id}/status/${task.updatedMs}`,
        message: {
          body: task.note ?? "",
          sender: task.to,
          timeMs: Number(task.updatedMs),
          status: `${prefix} · ${status}`,
        },
      };
    }
    if (filter === "All") {
      yield {
        taskEntryKey: `${task.id}/body`,
        message: { body: task.body, sender: task.from, timeMs: Number(task.createdMs), status: prefix },
      };
    }
  }
}

/** Card moves from the activity log; older daemons logged a destination per reorder. */
function* moves(card: BoardCard): Generator<FeedItem> {
  let previous: string | null = null;
  for (const entry of card.activity) {
    let transition: string;
    if (entry.text.startsWith("Moved: ")) transition = entry.text.slice("Moved: ".length);
    else if (entry.text.startsWith("Added to ")) {
      previous = entry.text.slice("Added to ".length);
      continue;
    } else if (entry.text.startsWith("Positioned in ")) {
      const destination = entry.text.slice("Positioned in ".length);
      const source = previous;
      previous = destination;
      if (source === null || source === destination) continue;
      transition = `${source} → ${destination}`;
    } else continue;
    yield {
      entry,
      activity: true,
      message: { body: transition, sender: entry.author, timeMs: Number(entry.timestampMs), status: "Card moved" },
    };
  }
}

/** `you` for the host, `unknown` for an empty sender (`ConversationReader.SenderLabel`). */
export function senderLabel(sender: string): string {
  return sender === "host" ? "you" : sender || "unknown";
}

/** `just now`, `1 minute ago`, `3 hours ago`, `2 days ago` (`ConversationReader.RelativeTime`). */
export function relativeTime(timeMs: number, nowMs = Date.now()): string {
  const minutes = Math.floor((nowMs - timeMs) / 60000);
  if (minutes < 1) return "just now";
  const count = minutes < 60 ? minutes : minutes < 1440 ? Math.floor(minutes / 60) : Math.floor(minutes / 1440);
  const unit = minutes < 60 ? "minute" : minutes < 1440 ? "hour" : "day";
  return `${count} ${unit}${count === 1 ? " ago" : "s ago"}`;
}
