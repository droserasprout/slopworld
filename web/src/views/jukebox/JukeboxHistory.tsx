//! Liked songs: the daemon's likes
//! document as a table, the selected like's fields to copy, and the document's editor.
//! `JukeboxService` owns the document; this file only shows and edits it.

import { createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import { writeClipboard } from "../../platform/clipboard";
import { formatLocal } from "../../platform/locale";
import type { JukeboxLike } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, Status, TextArea } from "../../ui/kit/Fields";
import { showNotice } from "../../ui/kit/notice";
import { openDialog } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";

export function openJukeboxHistory(): void {
  openDialog("Jukebox history", () => <JukeboxHistory />, { wide: true, resizable: true });
}

/** The station's own provenance as one line (`JukeboxHistory.Entry.Original`). */
function originalLine(like: Pick<JukeboxLike, "originalArtist" | "originalTitle">): string {
  return like.originalArtist ? `${like.originalArtist} - ${like.originalTitle}` : like.originalTitle;
}

/** "Artist - Title", or the title alone (`JukeboxHistory.Entry.Line`). */
function likeLine(like: Pick<JukeboxLike, "artist" | "title">): string {
  return like.artist ? `${like.artist} - ${like.title}` : like.title;
}

/** A like's identity across rereads of the document, which build new objects. */
export function likeKey(like: JukeboxLike): string {
  return JSON.stringify([like.at, like.source, like.artist, like.title, like.originalArtist, like.originalTitle]);
}

/** The mod's search (`JukeboxHistoryView.Matches`): any shown field, ignoring case. */
export function likeMatches(like: JukeboxLike, query: string, shownAt = like.at): boolean {
  const needle = query.trim().toLowerCase();
  if (!needle) return true;
  return [like.artist, like.title, like.source, like.at, shownAt, originalLine(like)].some((text) =>
    text.toLowerCase().includes(needle),
  );
}

/** The status line under the toolbar (`JukeboxHistoryView.DrawStatus`). */
export function historyStatus(total: number, shown: number, path: string): string {
  if (total === 0) return `No likes yet  -  ${path}`;
  return shown === total ? `${total} tracks  -  ${path}` : `${shown} of ${total} tracks`;
}

function JukeboxHistory() {
  const app = useApp();
  const { jukebox, preferences } = app.services;
  const likes = useValue(jukebox.likes.value);
  const loading = useValue(jukebox.likes.loading);
  const error = useValue(jukebox.likes.error);
  const layers = useValue(preferences.layers);
  const [query, setQuery] = createSignal("");
  const [selectedKey, select] = createSignal<string>();
  onSettled(() => {
    const release = jukebox.likes.retain();
    // The first retain reads already; an earlier holder's value may be old.
    if (!jukebox.likes.loading.get()) void jukebox.likes.refresh();
    return release;
  });

  const when = (at: string) => {
    const date = new Date(at);
    return Number.isNaN(date.getTime()) ? at : formatLocal(date, layers().device);
  };
  const all = () => likes()?.likes ?? [];
  const shown = createMemo(() => all().filter((like) => likeMatches(like, query(), when(like.at))));
  // By key, so a reread keeps the row selected, and a like the filter hides or the
  // document lost closes its details.
  const selected = () => shown().find((like) => likeKey(like) === selectedKey());
  const copy = (text: string) => {
    if (!text) return;
    void writeClipboard(app.hub.transport.kind, "clipboard", text)
      .then(() => showNotice(`copied ${text}`))
      .catch((failure: unknown) => showNotice(`could not copy: ${describeError(failure)}`, "danger"));
  };
  const field = (label: string, shown: string, value = shown) => (
    <div class="jukebox-history-field">
      <span class="jukebox-history-label">{label}</span>
      <button
        type="button"
        class="jukebox-history-value"
        title="Click to copy"
        disabled={!value}
        onClick={() => copy(value)}
      >
        {shown || "-"}
      </button>
    </div>
  );
  const columns: readonly [string, (like: JukeboxLike) => string][] = [
    ["When", (like) => when(like.at)],
    ["Source", (like) => like.source],
    ["Artist", (like) => like.artist],
    ["Title", (like) => like.title],
    ["Original", originalLine],
  ];

  return (
    <div class="jukebox-history">
      <div class="jukebox-toolbar">
        <input
          type="search"
          class="input jukebox-history-search"
          placeholder="Search liked songs…"
          aria-label="Search liked songs"
          onInput={(event) => setQuery(event.currentTarget.value)}
        />
        <Button kind="plain" disabled={!likes()} onClick={() => editLikes(app, likes()?.text ?? "")}>
          Edit file
        </Button>
        <Button kind="plain" disabled={loading()} onClick={() => void jukebox.likes.refresh()}>
          Refresh
        </Button>
      </div>
      <Show when={likes()}>
        {(document) => (
          <span class="jukebox-history-location" title={document().path}>
            {historyStatus(all().length, shown().length, document().path)}
          </span>
        )}
      </Show>
      <Status busy={loading() && !likes()} error={error()} />
      <div class="kit-table jukebox-history-table" role="table" aria-label="Liked songs">
        <div class="kit-table-row head" role="row">
          <For each={columns}>
            {([label]) => (
              <div class="kit-table-cell" role="columnheader">
                {label}
              </div>
            )}
          </For>
        </div>
        <Show
          when={shown().length}
          fallback={
            <div class="kit-table-empty">
              {all().length ? `No tracks match "${query().trim()}".` : "No liked songs yet."}
            </div>
          }
        >
          <For each={shown()}>
            {(like) => {
              const key = likeKey(like);
              return (
                <div
                  class={["kit-table-row", "jukebox-history-row", { selected: selectedKey() === key }]}
                  role="row"
                  aria-selected={selectedKey() === key ? "true" : "false"}
                  onClick={() => {
                    // Clicking the open row closes its details again.
                    select(selectedKey() === key ? undefined : key);
                  }}
                >
                  <For each={columns}>
                    {([, cell]) => (
                      <div class="kit-table-cell" role="cell">
                        {cell(like) || "-"}
                      </div>
                    )}
                  </For>
                </div>
              );
            }}
          </For>
        </Show>
      </div>
      <Show when={selected()}>
        {(like) => (
          <section class="jukebox-history-details" aria-label="Like details">
            <div class="jukebox-toolbar">
              <span class="jukebox-history-hint">Details - click a field to copy it</span>
              <Button kind="plain" onClick={() => copy(likeLine(like()))}>
                Copy line
              </Button>
            </div>
            {field("When", when(like().at), like().at)}
            {field("Source", like().source)}
            {field("Artist", like().artist)}
            {field("Title", like().title)}
            {field("Original", originalLine(like()))}
          </section>
        )}
      </Show>
    </div>
  );
}

/** Read the likes document, then edit it (`JukeboxLikesFile.Edit`). */
export async function openLikesEditor(app: ReturnType<typeof useApp>): Promise<void> {
  try {
    // `JukeboxService.likes` owns the document; a fresh read also updates an open History.
    const { likes } = app.services.jukebox;
    // Offline, a refresh resolves without reading: the editor would open on nothing.
    const generation = requireConnection(app.hub);
    await likes.refresh();
    requireConnection(app.hub, generation);
    const failure = likes.error.get();
    if (failure) throw new Error(failure);
    editLikes(app, likes.value.get()?.text ?? "");
  } catch (failure) {
    showNotice(`could not open liked songs: ${describeError(failure)}`, "danger");
  }
}

/** The likes document in a text editor; saving refuses a document that changed meanwhile. */
function editLikes(app: ReturnType<typeof useApp>, original: string): void {
  openDialog(
    "Edit liked songs",
    (close) => {
      const [text, setText] = createSignal(original);
      const [saving, setSaving] = createSignal(false);
      const [error, setError] = createSignal("");
      const save = async () => {
        setSaving(true);
        setError("");
        try {
          await app.services.jukebox.saveLikes(text(), original);
          close();
        } catch (failure) {
          setError(`Could not save likes. ${describeError(failure)}`);
        } finally {
          setSaving(false);
        }
      };
      return (
        <div class="jukebox-likes-editor">
          <TextArea label="Liked songs" monospace rows={18} initial={original} onInput={setText} />
          <Status error={error()} />
          <div class="dialog-actions">
            <Button onClick={close}>Cancel</Button>
            <Button kind="primary" disabled={saving() || text() === original} onClick={() => void save()}>
              Save
            </Button>
          </div>
        </div>
      );
    },
    { wide: true, resizable: true },
  );
}
