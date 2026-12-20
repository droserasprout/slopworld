//! The Feed block shared by the board's card window and the task reader: All / Comments / Status changes, the comment box (Post, or
//! Save while editing a comment), and the entries with their ⋯ menus. Board entries
//! are edited or deleted by admins; task entries are removed from the feed locally
//! through the shared preference `taskFeedDismissals`.

import type { JSX } from "@solidjs/web";
import { createMemo, createSignal, Show } from "solid-js";
import { type AppContext, useApp } from "../../app/context";
import type { BoardChange } from "../../app/services/boards";
import type { BoardCard, ProjectBoard, Task } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { useMinuteClock } from "../../ui/clock";
import { Button, TextArea } from "../../ui/kit/Fields";
import { Icon } from "../../ui/kit/Icon";
import { type MenuItem, openMenuUnder } from "../../ui/kit/overlay";
import { Selector } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { type ConversationEntry, ConversationFeed } from "./ConversationFeed";
import { buildFeed, FEED_FILTERS, type FeedFilter, type FeedItem } from "./feed";
import "./tasks.css";

const DISMISSALS = "taskFeedDismissals";

function dismissals(app: AppContext): ReadonlySet<string> {
  const saved = app.services.preferences.layers.get().shared[DISMISSALS];
  return new Set(Array.isArray(saved) ? saved.filter((key): key is string => typeof key === "string") : []);
}

/** Keys are `<task id>/…`; a dismissal outlives its task only until the next one is written. */
function dismiss(app: AppContext, key: string): void {
  const tasks = app.services.tasks.feed.value.get();
  const live = tasks && new Set(tasks.map((task) => task.id));
  const kept = [...dismissals(app)].filter((saved) => !live || live.has(saved.slice(0, saved.indexOf("/"))));
  app.services.preferences.set("shared", DISMISSALS, [...kept, key]);
}

export function CardFeed(props: {
  /** The card whose comments and moves join the feed; absent for a task alone. */
  board?: ProjectBoard;
  card?: BoardCard;
  /** The tasks whose bodies and status updates join the feed. */
  tasks: readonly Task[];
  writable: boolean;
  admin: boolean;
  /** Reports a failed board change. */
  onError: (message: string | null) => void;
  /** The card's comments and activity are still being read. */
  loading?: boolean;
  /** Told, as the comment box changes, whether it holds text not yet posted or saved. */
  onDraft?: (unsaved: boolean) => void;
  class?: string;
}): JSX.Element {
  const app = useApp();
  const { boards, preferences } = app.services;
  const layers = useValue(preferences.layers);
  const busy = useValue(boards.busy);
  const [filter, setFilter] = createSignal<FeedFilter>("All");
  const [comment, setComment] = createSignal("");
  const [editing, setEditing] = createSignal<bigint | null>(null);
  /** The text of the comment being edited, as saved. */
  let editedFrom = "";
  // Handlers only: a write reads back the old value until the next flush, so the
  // report is worked out from what is being written.
  const setDraft = (text: string, entry: bigint | null) => {
    setComment(text);
    setEditing(entry);
    props.onDraft?.(entry === null ? text.trim() !== "" : text !== editedFrom);
  };
  const now = useMinuteClock();

  const save = (body: BoardChange, done?: () => void) => {
    props.onError(null);
    void boards.edit(body).then(done, (failure) => props.onError(describeError(failure)));
  };
  const ids = () => ({ board: props.board!.id, card: props.card!.id });

  const items = createMemo<FeedItem[]>(() => {
    const hidden = (layers(), dismissals(app));
    return buildFeed(props.card ?? null, props.tasks, filter()).filter(
      (item) => !item.taskEntryKey || !hidden.has(item.taskEntryKey),
    );
  });

  const entryMenu = (item: FeedItem): ((anchor: HTMLElement) => void) | undefined => {
    if (item.entry) {
      if (!props.card || !props.admin || !props.writable) return undefined;
      const entry = item.entry;
      return (anchor) => {
        const menu: MenuItem[] = [];
        if (!item.activity) {
          menu.push({
            label: "Edit comment",
            run: () => {
              editedFrom = entry.text;
              setDraft(entry.text, entry.id);
            },
          });
        }
        menu.push({
          label: item.activity ? "Delete activity" : "Delete comment",
          run: () =>
            save({ ...ids(), action: item.activity ? "remove-activity" : "remove-comment", text: String(entry.id) }),
        });
        openMenuUnder(anchor, menu);
      };
    }
    const key = item.taskEntryKey;
    return key
      ? (anchor) => openMenuUnder(anchor, [{ label: "Remove from feed", run: () => dismiss(app, key) }])
      : undefined;
  };

  const post = () => {
    const text = comment();
    if (!props.card || !text.trim() || !props.writable || busy()) return;
    const entry = editing();
    save(
      entry === null
        ? { ...ids(), action: "comment", text }
        : { ...ids(), action: "edit-comment", entryId: entry, text },
      () => {
        if (comment() !== text) return;
        setDraft("", null);
      },
    );
  };

  const entries = (): ConversationEntry[] =>
    items().map((item, index) => ({
      key: item.taskEntryKey ?? `${item.activity ? "activity" : "comment"}:${item.entry?.id ?? index}`,
      message: item.message,
      menu: entryMenu(item),
      markdown: !!item.entry && !item.activity,
    }));

  return (
    <div class={["task-feed", props.class]}>
      <div class="task-feed-head">
        <span>Feed</span>
        <span class="task-feed-filter">
          <Selector
            value={filter}
            onChange={setFilter}
            options={FEED_FILTERS.map((value) => ({ value, label: value }))}
          />
        </span>
      </div>
      <Show when={props.card && props.writable}>
        <div class="task-reader-row">
          <TextArea
            label="Comment"
            value={comment()}
            placeholder="Write a comment…"
            onInput={(text) => setDraft(text, editing())}
            rows={3}
            onSubmit={post}
          />
          <Button disabled={busy() || !comment().trim()} onClick={post}>
            {editing() === null ? "Post" : "Save"}
          </Button>
          <Show when={editing() !== null}>
            <Button
              kind="plain"
              title="Stop editing"
              onClick={() => {
                setDraft("", null);
              }}
            >
              <Icon slot="cross" />
            </Button>
          </Show>
        </div>
      </Show>
      <Show
        when={entries().length}
        fallback={<p class="task-reader-line">{props.loading ? "Loading the feed…" : "No entries in this feed."}</p>}
      >
        <ConversationFeed entries={entries()} now={now()} />
      </Show>
    </div>
  );
}
