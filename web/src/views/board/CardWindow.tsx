//! The open card, as a
//! Trello-style card window over the board: the title edited in place, the list it
//! is in, the assignee, the description, link chips with an editor that suggests
//! worktrees, tasks and cards, the card's feed, and the card actions (Spawn
//! worker, Archive, Delete card). Read-only boards and archived cards show
//! the same content; an archived card says when it was archived and offers Restore.

import type { JSX } from "@solidjs/web";
import { createEffect, createMemo, createSignal, For, onSettled, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import type { BoardChange } from "../../app/services/boards";
import type { BoardCard, BoardLink, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { closeOrAsk } from "../../ui/kit/draftGuard";
import { ExternalLink } from "../../ui/kit/ExternalLink";
import { TextArea } from "../../ui/kit/Fields";
import { trapTab } from "../../ui/kit/focusTrap";
import { Icon } from "../../ui/kit/Icon";
import { openMenuUnder } from "../../ui/kit/overlay";
import { Selector } from "../../ui/kit/Selector";
import { useLocalTime } from "../../ui/localTime";
import { useValue } from "../../ui/reactive";
import { FlowActivity, type SubjectRefs } from "../flows/FlowActivity";
import { MarkdownText } from "../markdown/MarkdownText";
import { openLandDialog } from "../projects/LandDialog";
import { CardFeed } from "../tasks/CardFeed";
import { relativeTime } from "../tasks/feed";
import { useFullTasks } from "../tasks/fullTasks";
import { openTask } from "../tasks/taskActions";
import { BoardError } from "./BoardError";
import { BoardIconButton } from "./BoardIconButton";
import {
  assigneeChoices,
  assigneeLabel,
  type Choice,
  type LinkContext,
  landableWorktree,
  linkKinds,
  linkLabel,
  linkReady,
  linkSuggestions,
  oneLine,
  PRIORITIES,
  priorityLabel,
  resolveCard,
  storedTarget,
  suggestionText,
  type WorktreeTarget,
} from "./boardModel";
import { attachPictures, CardChecklist, CardLabels, CardPictures, pictureFiles } from "./CardMetadata";
import {
  boardProject,
  type CardTarget,
  cardBrief,
  deleteCard,
  namedProjects,
  quietly,
  spawnCardWorker,
} from "./cardActions";

export function CardWindow(props: {
  boards: readonly ProjectBoard[];
  board: ProjectBoard;
  card: BoardCard;
  /** The card takes edits: the board is writable and the card is not archived. */
  writable: boolean;
  /** An archived card can be restored: the board is writable. */
  restorable: boolean;
  admin: boolean;
  busy: boolean;
  /** The card is a summary until its own read brings its comments and activity. */
  loading: boolean;
  edit: (body: BoardChange) => Promise<void>;
  /** The last refused or failed change; the window covers the board, which would show it. */
  error: string | null;
  onError: (message: string | null) => void;
  openCard: (board: string, card: string) => void;
  close: () => void;
  /** The Board pane showing the window; closing it asks while a draft is unsaved. */
  pane: string;
  /** The Board pane is shown, not stacked behind another. */
  visible: boolean;
}): JSX.Element {
  const app = useApp();
  const localTime = useLocalTime();
  const tasks = useValue(app.services.tasks.feed.value);
  const sessions = useValue(app.hub.sessions);
  const projects = useValue(app.services.projects.catalog.value);
  const scopes = useValue(app.services.projects.scopes);
  // Hidden behind another pane, the window holds no task poll and reads nothing.
  createEffect(
    () => props.visible,
    (visible) => (visible ? app.services.tasks.retain() : undefined),
  );

  const editable = () => props.writable && !props.busy;
  const ids = () => ({ board: props.board.id, card: props.card.id });
  const save = (body: BoardChange) => props.edit({ ...ids(), ...body });
  const quiet = quietly(save);
  /** The card's list; for an archived card, the list it left. */
  const column = () =>
    props.board.columns.find((each) =>
      [...each.cards, ...each.archivedCards].some((card) => card.id === props.card.id),
    );
  const projectName = () => boardProject(projects(), props.board);
  /** Runs and decisions about this card: by ID or key, and through the worktrees it links. */
  const flowRefs = createMemo(
    (): SubjectRefs => ({
      projects: projectName() ? [props.board.id, projectName()!] : [],
      cards: [props.card.id, props.card.key, ...props.card.previousKeys].filter(Boolean),
      worktrees: props.card.links
        .filter((link) => link.kind === "worktree" && link.target !== "main")
        .map((link) => link.target),
    }),
  );
  const context = createMemo<LinkContext>(() => ({
    boards: props.boards,
    board: props.board,
    tasks: tasks() ?? [],
    worktrees: scopes()
      .filter((scope) => !projectName() || scope.project === projectName())
      .map((scope): WorktreeTarget => ({ id: scope.worktree, project: scope.project, label: scope.label })),
  }));
  // The feed holds list rows; the card's feed shows its tasks whole.
  const linkedTasks = useFullTasks(
    app,
    () => props.card.links.filter((link) => link.kind === "task").map((link) => link.target),
    () => props.visible,
  );

  // Drafts are null until edited and shown over the card's value. A derived signal
  // would recompute from each polled card snapshot and drop text mid-edit.
  // The title saves on Enter or when it loses focus; Escape puts it back.
  const [titleDraft, setTitleDraft] = createSignal<string | null>(null);
  const title = () => titleDraft() ?? props.card.title;
  const setTitle = (text: string | null) => setTitleDraft(text === props.card.title ? null : text);
  /** The draft left the field without being saved. */
  const [titleUnsaved, setTitleUnsaved] = createSignal(false);
  // The field's text, not `title()`: Escape blurs before the cleared draft is readable.
  const saveTitle = (field: string) => {
    // Leaving an untouched older title that has a line break must not rewrite it.
    const text = field === props.card.title ? field : oneLine(field);
    const settle = () => {
      setTitleDraft(null);
      setTitleUnsaved(false);
    };
    if (!text || text === props.card.title) {
      settle();
      return;
    }
    // While another change is in flight, or after a failure, the draft waits for the next Enter or blur.
    setTitleUnsaved(true);
    if (!props.busy) void save({ action: "title", text }).then(settle, () => {});
  };

  const [descriptionDraft, setDescriptionDraft] = createSignal<string | null>(null);
  const description = () => descriptionDraft() ?? props.card.description;
  const setDescription = (text: string | null) => setDescriptionDraft(text);
  const [describing, setDescribing] = createSignal(false);

  const cancelDescription = () => {
    setDescription(null);
    setDescribing(false);
  };
  const saveDescription = () => {
    const text = description();
    if (!editable() || text === props.card.description) return;
    void save({ action: "describe", text }).then(
      () => {
        if (description() === text) cancelDescription();
      },
      () => {},
    );
  };

  // Leaving the window asks before dropping drafts. The title saves on blur, so it counts
  // only once a save did not go through.
  const [unsavedComment, setUnsavedComment] = createSignal(false);
  const unsavedDescription = () => {
    const draft = descriptionDraft();
    return draft !== null && draft !== props.card.description;
  };
  const unsavedDrafts = () =>
    [titleUnsaved() && !props.busy && "title", unsavedDescription() && "description", unsavedComment() && "comment"]
      .filter((name) => !!name)
      .join(" and ");
  const leave = (go: () => void) => {
    const drafts = unsavedDrafts();
    closeOrAsk(!!drafts, go, `Close the card and discard the unsaved ${drafts}?`);
  };
  const close = () => leave(props.close);
  createEffect(
    () => !!unsavedDrafts(),
    (unsaved) => {
      if (!unsaved) return;
      const pane = untrack(() => props.pane);
      app.workspace.closeGuards.set(pane, () => {
        leave(() => {
          app.workspace.closeGuards.delete(pane);
          app.workspace.close(pane);
        });
        return false;
      });
      const beforeUnload = (event: BeforeUnloadEvent) => event.preventDefault();
      window.addEventListener("beforeunload", beforeUnload);
      return () => {
        app.workspace.closeGuards.delete(pane);
        window.removeEventListener("beforeunload", beforeUnload);
      };
    },
  );

  const target = (): CardTarget => ({ app, card: props.card, save, onError: props.onError });
  /** A task prefilled from the card: its title, then the description as currently edited. */
  const brief = () => cardBrief(props.card, description());
  const spawn = (anchor: HTMLElement) => {
    const name = projectName();
    const open = (project: string) => spawnCardWorker(target(), project, brief());
    if (name) open(name);
    else
      openMenuUnder(
        anchor,
        namedProjects(projects()).map((project) => ({ label: project, run: () => open(project) })),
      );
  };
  // Both close the window first: the card leaves the board the catalog shows.
  const remove = () => {
    const card = ids();
    const save = (body: BoardChange) => {
      props.close();
      return props.edit({ ...card, ...body });
    };
    deleteCard({ ...target(), save });
  };
  const archive = () => {
    const card = ids();
    props.close();
    quietly(props.edit)({ ...card, action: "archive-card" });
  };
  const archivedMs = () => Number(props.card.archivedMs);

  const activate = (link: BoardLink) => {
    if (link.kind === "card") {
      const destination = resolveCard(props.boards, props.board, link.target);
      if (destination) leave(() => props.openCard(destination.board.id, destination.card.id));
    } else if (link.kind === "task") openTask(app, link.target);
  };
  const actionable = (link: BoardLink) =>
    (link.kind === "card" && !!resolveCard(props.boards, props.board, link.target)) ||
    (link.kind === "task" && (tasks() ?? []).some((task) => task.id === link.target));

  // Pictures pasted or dropped anywhere on the card attach to it; text pastes are untouched.
  const receivePictures = (event: ClipboardEvent | DragEvent) => {
    const data = event instanceof ClipboardEvent ? event.clipboardData : event.dataTransfer;
    const files = pictureFiles(data);
    if (!files.length || !props.writable) return;
    // Office apps copy text with a rendered image; into a text field that is a text paste.
    const typing = event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement;
    if (typing && data?.types.includes("text/plain")) return;
    event.preventDefault();
    if (!editable()) {
      props.onError("Wait for the current change to save, then add the picture again.");
      return;
    }
    void attachPictures(files, save).then(
      (skipped) => {
        if (skipped) props.onError(skipped);
      },
      () => {},
    );
  };

  let dialog!: HTMLDivElement;
  onSettled(() => {
    const previous = document.activeElement as HTMLElement | null;
    dialog.focus();
    // Escape closes the card even when focus fell back to the page (a button that
    // disabled itself), but not while a menu or a dialog above it takes the key.
    const onEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      const target = event.target instanceof Element ? event.target : null;
      const owner = target?.closest("[role=dialog]");
      if ((owner && owner !== dialog) || document.querySelector("[role=menu]")) return;
      event.preventDefault();
      event.stopPropagation();
      close();
    };
    document.addEventListener("keydown", onEscape);
    return () => {
      document.removeEventListener("keydown", onEscape);
      previous?.focus?.();
    };
  });

  return (
    <div
      class="card-window-backdrop"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) close();
      }}
    >
      <div
        ref={dialog}
        class="card-window"
        role="dialog"
        aria-modal="true"
        aria-label={`Card ${props.card.key}`}
        tabindex="-1"
        onKeyDown={(event) => {
          if (event.key === "Tab") trapTab(event.currentTarget, event);
        }}
        onPaste={receivePictures}
        onDrop={receivePictures}
        onDragOver={(event) => {
          if (props.writable && event.dataTransfer?.types.includes("Files")) event.preventDefault();
        }}
      >
        <BoardError message={props.error} dismiss={() => props.onError(null)} />
        <header class="card-window-head">
          <span class="card-window-key">
            {props.card.key}
            <CardTime verb="created" ms={props.card.createdMs} />
            <CardTime verb="updated" ms={props.card.updatedMs} />
          </span>
          <BoardIconButton label="Close card" title="Close (Esc)" class="card-window-close" onClick={close} />
          <Show when={archivedMs()}>
            <div class="card-archived" role="status">
              <Icon slot="archive" />
              <span title={localTime(archivedMs())}>
                Archived {relativeTime(archivedMs())}. It takes no changes until restored.
              </span>
              <Show when={props.restorable}>
                <button
                  type="button"
                  class="btn"
                  disabled={props.busy}
                  onClick={() => quiet({ action: "restore-card" })}
                >
                  <Icon slot="refresh" /> Restore
                </button>
              </Show>
              <Show when={props.restorable && props.admin}>
                <button type="button" class="btn danger" disabled={props.busy} onClick={remove}>
                  <Icon slot="trash" /> Delete card…
                </button>
              </Show>
            </div>
          </Show>
          <Show when={props.writable} fallback={<h2 class="card-window-title">{props.card.title}</h2>}>
            <textarea
              class="card-window-title editable"
              rows={1}
              aria-label="Card title"
              value={title()}
              readonly={props.busy}
              onInput={(event) => {
                setTitle(event.currentTarget.value);
                grow(event.currentTarget);
              }}
              ref={(element) => queueMicrotask(() => grow(element))}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  event.currentTarget.blur();
                } else if (event.key === "Escape") {
                  event.preventDefault();
                  setTitle(null);
                  event.currentTarget.value = props.card.title;
                  event.currentTarget.blur();
                }
              }}
              onBlur={(event) => saveTitle(event.currentTarget.value)}
            />
          </Show>
          <div class="card-window-meta">
            <span class="card-window-label">In list</span>
            <Show when={editable()} fallback={<span class="card-window-chip">{column()?.name}</span>}>
              <Selector
                label="List"
                value={() => column()?.id ?? ""}
                onChange={(destination) => {
                  if (destination !== column()?.id) quiet({ action: "move-card", column: destination });
                }}
                options={props.board.columns.map((each) => ({ value: each.id, label: each.name }))}
              />
            </Show>
            <span class="card-window-label">Assigned to</span>
            <Show
              when={editable()}
              fallback={<span class="card-window-chip">{assigneeLabel(props.card.assignee)}</span>}
            >
              <Selector
                label="Assigned to"
                value={() => props.card.assignee}
                placeholder={assigneeLabel(props.card.assignee)}
                onChange={(assignee) => {
                  if (assignee !== props.card.assignee) quiet({ action: "assign", text: assignee });
                }}
                options={() => assigneeChoices(props.board, sessions())}
              />
            </Show>
            <span class="card-window-label">Priority</span>
            <Show
              when={editable()}
              fallback={<span class="card-window-chip">{priorityLabel(props.card.priority)}</span>}
            >
              <Selector
                label="Priority"
                value={() => props.card.priority}
                onChange={(priority) => {
                  if (priority !== props.card.priority) quiet({ action: "priority", text: priority });
                }}
                options={PRIORITIES}
              />
            </Show>
          </div>
        </header>
        <div class="card-window-body">
          <div class="card-window-main">
            <CardLabels
              board={props.board}
              card={props.card}
              writable={props.writable}
              editable={editable()}
              save={save}
            />
            <section class="card-section" aria-label="Description">
              <h3>
                <Icon slot="description" /> Description
                <Show when={props.writable && props.card.description && !describing()}>
                  <BoardIconButton
                    label="Edit the description"
                    icon="edit"
                    class="card-description-edit-button"
                    disabled={!editable()}
                    onClick={() => setDescribing(true)}
                  />
                </Show>
              </h3>
              <Show
                when={props.writable}
                fallback={
                  <Show
                    when={props.card.description}
                    fallback={<p class={["card-description", "empty"]}>No description.</p>}
                  >
                    <MarkdownText class="card-description" text={props.card.description} />
                  </Show>
                }
              >
                <Show
                  when={describing()}
                  fallback={
                    <Show
                      when={props.card.description}
                      fallback={
                        <button
                          type="button"
                          class={["card-description", "editable", "empty"]}
                          disabled={!editable()}
                          onClick={() => setDescribing(true)}
                        >
                          Add a more detailed description…
                        </button>
                      }
                    >
                      {/* Links inside stay clickable, so the text is no button: a click that
                          selects nothing opens the editor, and the heading's pencil is the key path. */}
                      <div
                        class={["card-description-view", { editable: editable() }]}
                        onClick={() => {
                          if (editable() && !window.getSelection()?.toString()) setDescribing(true);
                        }}
                      >
                        <MarkdownText class="card-description" text={props.card.description} />
                      </div>
                    </Show>
                  }
                >
                  <TextArea
                    class="card-description-edit"
                    rows={6}
                    label="Description"
                    value={description()}
                    autofocus
                    onInput={setDescription}
                    onSubmit={saveDescription}
                    onEscape={cancelDescription}
                  />
                  <div class="board-entry-actions">
                    <button
                      type="button"
                      class="btn primary"
                      disabled={props.busy || description() === props.card.description}
                      onClick={saveDescription}
                    >
                      Save
                    </button>
                    <button type="button" class="btn plain" onClick={cancelDescription}>
                      Cancel
                    </button>
                  </div>
                </Show>
              </Show>
            </section>
            <CardChecklist card={props.card} writable={props.writable} editable={editable()} save={save} />
            <CardPictures
              card={props.card}
              writable={props.writable}
              editable={editable()}
              save={save}
              onError={props.onError}
            />
            <FlowActivity refs={flowRefs()} />
            <section class="card-section" aria-label="Links">
              <h3>
                <Icon slot="link" /> Links
              </h3>
              <Show
                when={props.card.links.length}
                fallback={
                  <Show when={!props.writable}>
                    <p class="card-empty">No links.</p>
                  </Show>
                }
              >
                <ul class="card-links">
                  <For each={props.card.links} keyed={(link) => `${link.kind}\0${link.target}`}>
                    {(link) => (
                      <li class="card-link">
                        <span class="card-link-kind">{link().kind}</span>
                        <Show
                          when={link().kind === "url" && /^https?:\/\//i.test(link().target)}
                          fallback={
                            <Show
                              when={actionable(link())}
                              fallback={<span class="card-link-label">{linkLabel(link(), context())}</span>}
                            >
                              <button type="button" class="card-link-label link" onClick={() => activate(link())}>
                                {linkLabel(link(), context())}
                              </button>
                            </Show>
                          }
                        >
                          <ExternalLink class="card-link-label link" href={link().target}>
                            {link().target}
                          </ExternalLink>
                        </Show>
                        <Show when={landableWorktree(link(), context())}>
                          {(tree) => (
                            <button
                              type="button"
                              class="card-link-action"
                              title="Fast-forward the main checkout's branch to this worktree"
                              onClick={() =>
                                openLandDialog(app, { project: tree().project, id: tree().id, label: tree().label })
                              }
                            >
                              Land…
                            </button>
                          )}
                        </Show>
                        <Show when={props.writable}>
                          <BoardIconButton
                            label={`Remove link ${link().target}`}
                            title="Remove link"
                            disabled={!editable()}
                            onClick={() => quiet({ action: "unlink", kind: link().kind, text: link().target })}
                          />
                        </Show>
                      </li>
                    )}
                  </For>
                </ul>
              </Show>
              <Show when={props.writable}>
                <LinkEditor
                  card={props.card}
                  context={context()}
                  kinds={linkKinds(props.board)}
                  editable={editable()}
                  save={(kind, text) => save({ action: "link", kind, text })}
                />
              </Show>
            </section>
            <section class="card-section" aria-label="Feed">
              <CardFeed
                board={props.board}
                card={props.card}
                tasks={linkedTasks()}
                writable={editable()}
                admin={props.admin}
                onError={props.onError}
                loading={props.loading}
                onDraft={setUnsavedComment}
                class="card-feed"
              />
            </section>
          </div>
          <Show when={props.writable}>
            <aside class="card-window-actions" aria-label="Card actions">
              <h4>Actions</h4>
              <button
                type="button"
                class="card-action"
                disabled={!editable()}
                onClick={(event) => spawn(event.currentTarget)}
              >
                <Icon slot="person" /> Spawn worker
              </button>
              <button type="button" class="card-action" disabled={!editable()} onClick={archive}>
                <Icon slot="archive" /> Archive
              </button>
              <Show when={props.admin}>
                <button type="button" class="card-action danger" disabled={!editable()} onClick={remove}>
                  <Icon slot="trash" /> Delete card…
                </button>
              </Show>
            </aside>
          </Show>
        </div>
      </div>
    </div>
  );
}

/** Size a title field to its text. */
function grow(element: HTMLTextAreaElement): void {
  element.style.height = "auto";
  element.style.height = `${element.scrollHeight}px`;
}

/**
 * Add link: kind, a value with up to six suggestions, ✓ and ×.
 * A card value may be typed as its key; a worktree is picked by label and saved by path.
 */
function LinkEditor(props: {
  card: BoardCard;
  context: LinkContext;
  kinds: readonly string[];
  editable: boolean;
  save: (kind: string, text: string) => Promise<void>;
}): JSX.Element {
  const [open, setOpen] = createSignal(false);
  const [kind, setKind] = createSignal("worktree");
  const [text, setText] = createSignal("");
  const [picked, setPicked] = createSignal<WorktreeTarget>();
  const [focused, setFocused] = createSignal(false);
  let field!: HTMLInputElement;

  const suggestions = () =>
    focused()
      ? linkSuggestions(kind(), text(), props.card, props.context).filter(
          (choice) => choice.value !== storedTarget(kind(), text(), props.context, picked()),
        )
      : [];
  const ready = () => props.editable && linkReady(kind(), text(), props.card, props.context, picked());
  const reset = () => {
    setText("");
    setPicked(undefined);
    if (field) field.value = "";
  };
  const submit = () => {
    if (!ready()) return;
    const kindNow = kind();
    const typed = text();
    void props.save(kindNow, storedTarget(kindNow, typed, props.context, picked())).then(
      () => {
        if (kind() !== kindNow || text() !== typed) return;
        reset();
        setOpen(false);
      },
      () => {},
    );
  };
  const choose = (choice: Choice) => {
    const value = suggestionText(kind(), choice, props.context);
    setPicked(props.context.worktrees.find((tree) => tree.id === choice.value && kind() === "worktree"));
    setText(value);
    field.value = value;
    field.focus();
  };

  return (
    <Show
      when={open()}
      fallback={
        <button type="button" class="card-add-link" disabled={!props.editable} onClick={() => setOpen(true)}>
          <Icon slot="add" /> Add link
        </button>
      }
    >
      <div class="card-link-editor">
        <Selector
          label="Link kind"
          value={kind}
          onChange={(next) => {
            setKind(next);
            reset();
            field.focus();
          }}
          options={props.kinds.map((value) => ({ value, label: value }))}
        />
        <div class="card-link-field">
          <input
            ref={(element) => {
              field = element;
              queueMicrotask(() => element.focus());
            }}
            class="input"
            aria-label="Link value"
            placeholder="Link value"
            autocomplete="off"
            spellcheck={false}
            value={text()}
            onInput={(event) => {
              setText(event.currentTarget.value);
              if (picked()?.label !== event.currentTarget.value) setPicked(undefined);
            }}
            onFocus={() => setFocused(true)}
            onBlur={() => setTimeout(() => setFocused(false), 120)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                submit();
              } else if (event.key === "Escape") {
                event.preventDefault();
                reset();
                setOpen(false);
              }
            }}
          />
          <Show when={suggestions().length}>
            <ul class="card-link-suggestions" role="listbox" aria-label="Suggestions">
              <For each={suggestions()} keyed={(choice) => choice.value}>
                {(choice) => (
                  <li
                    role="option"
                    aria-selected="false"
                    onMouseDown={(event) => {
                      event.preventDefault();
                      choose(choice());
                    }}
                  >
                    {choice().label}
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </div>
        <button type="button" class="btn primary" disabled={!ready()} onClick={submit}>
          Add
        </button>
        <BoardIconButton
          label="Cancel"
          onClick={() => {
            reset();
            setOpen(false);
          }}
        />
      </div>
    </Show>
  );
}

/** A card time after its key, full date on hover. Zero is unknown: a card older than its
 *  times, with no recorded history, shows nothing. */
function CardTime(props: { verb: string; ms: bigint }) {
  const localTime = useLocalTime();
  const ms = () => Number(props.ms);
  return (
    <Show when={ms()}>
      <span class="card-window-time" title={localTime(ms())}>
        {" · "}
        {props.verb} {relativeTime(ms())}
      </span>
    </Show>
  );
}
