import { createEffect, createMemo, createSignal, For, onSettled, Show } from "solid-js";
import { useApp, type AppContext } from "../../app/context";
import type { BoardChange } from "../../app/services/boards";
import type { BoardCard, ProjectBoard } from "../../protocol/gen/slopworld_pb";
import { describeError } from "../../protocol/wire";
import { Button, EmptyState, Field, Select, Status, TextArea, TextInput } from "../../ui/kit/Fields";
import { confirmAction, openDialog } from "../../ui/kit/overlay";
import { formatLocal } from "../../platform/locale";
import { useValue } from "../../ui/reactive";
import { requireConnection } from "../../app/services/connection";
import { findView } from "../../workspace/layout";
import { openTask } from "../tasks/taskActions";
import type { ViewDefinition, ViewProps } from "../registry";
import "./board.css";
import { Icon } from "../../ui/kit/Icon";

export function toggleBoard(app: AppContext): void {
  const layout = app.workspace.layout.get();
  const board = layout && findView(layout, "board");
  if (board) app.workspace.close(board.id);
  else app.workspace.open("board");
}

function BoardView(props: ViewProps) {
  const app = useApp();
  const service = app.services.boards;
  const catalog = useValue(service.catalog.value);
  const loadError = useValue(service.catalog.error);
  const loading = useValue(service.catalog.loading);
  const busy = useValue(service.busy);
  const connection = useValue(app.hub.status);
  const projects = useValue(app.services.projects.catalog.value);
  const sessions = useValue(app.hub.sessions);
  const [error, setError] = createSignal<string | null>(null);
  const [search, setSearch] = createSignal("");
  const [assignee, setAssignee] = createSignal("");
  const boards = () => catalog()?.boards ?? [];
  const selected = createMemo(() => boards().find((board) => board.id === props.pane.props.board) ?? boards()[0]);
  const selectedCard = createMemo(() => selected()?.columns.flatMap((column) => column.cards).find((card) => card.id === props.pane.props.card));
  const canWrite = () => !selected()?.archived && !!catalog()?.canWrite;
  const canAdmin = () => !!catalog()?.canAdmin;
  const disabled = () => busy() || connection().kind !== "connected" || !!loadError();
  const projectChoices = () => (projects() ?? []).filter(({ project }) =>
    project.id && project.name && !boards().some((board) => board.id === project.id && !board.archived));

  createEffect(() => props.visible(), (visible) => visible ? service.watch() : undefined);

  const select = (board: string, card = "") => {
    app.workspace.setProps(props.pane.id, { board, card });
  };
  const edit = async (body: BoardChange) => {
    setError(null);
    try {
      await service.edit(body);
    } catch (error) {
      setError(describeError(error));
      throw error;
    }
  };
  const command = (body: BoardChange) => void edit(body).catch(() => {});
  const removeArchive = (board: ProjectBoard) => {
    const generation = app.hub.generation;
    confirmAction("Delete archive", `Permanently delete “${board.name}” and every card it contains?`, "Delete archive",
      () => {
        if (generation === app.hub.generation) command({ action: "delete-archive", board: board.id, confirm: true });
        else setError("Connection changed. Reopen the archive before deleting it.");
      }, true);
  };
  const textEdit = (title: string, label: string, body: BoardChange, initial = "", multiline = false) =>
    openDialog(title, (close) => (
      <BoardTextForm label={label} initial={initial} multiline={multiline} close={close} allowBlank={body.action === "describe" || body.action === "assign"}
        save={(text) => edit({ ...body, text })} />
    ));
  const visibleCards = (cards: BoardCard[]) => {
    const query = search().trim().toLowerCase();
    return cards.filter((card) =>
      (!assignee() || assignee() === card.assignee) &&
      (!query || [card.key, card.title, card.description].some((value) => value.toLowerCase().includes(query))));
  };
  const resolveCard = (target: string) => {
    const cards = boards().flatMap((board) => board.columns.flatMap((column) => column.cards.map((card) => ({ board, card }))));
    const exact = cards.find(({ card }) => card.id === target);
    if (exact) return exact;
    const key = target.toLowerCase();
    const matches = cards.filter(({ card }) => card.key.toLowerCase() === key);
    if (!matches.length) return cards.find(({ card }) => card.previousKeys.some((alias) => alias.toLowerCase() === key));
    return matches.length === 1 ? matches[0] : matches.find(({ board }) => board.id === selected()?.id);
  };

  return (
    <section class="board-view">
      <header class="board-toolbar">
        <Field label="Board">
          <Select value={() => selected()?.id ?? ""} onChange={(id) => {
            setSearch("");
            setAssignee("");
            select(id);
          }} options={boards().map((board) => ({ value: board.id, label: board.name + (board.archived ? " (archive)" : "") }))} />
        </Field>
        <Field label="Search cards"><TextInput type="search" onInput={setSearch} initial={search()} /></Field>
        <Field label="Assignee">
          <Select value={assignee} onChange={setAssignee} options={[
            { label: "Anyone", value: "" },
            ...[...new Set(selected()?.columns.flatMap((column) => column.cards.map((card) => card.assignee)).filter(Boolean))]
              .map((name) => ({ label: name, value: name })),
          ]} />
        </Field>
        <Button disabled={loading()} onClick={() => void service.catalog.refresh()}>Refresh</Button>
        <Show when={canAdmin() && projectChoices().length}>
          <Button disabled={disabled()} onClick={() => openDialog("Enable project board", (close) => (
            <EnableBoard projects={projectChoices().map(({ project }) => ({ value: project.id!, label: project.name! }))}
              close={close} save={async (board, text, prefix) => {
                await edit({ action: "enable-board", board, text, prefix });
                select(board);
              }} />
          ))}>Enable board</Button>
        </Show>
      </header>
      <Status busy={loading() || busy()} error={loadError() ?? error()} />
      <Show when={selected()} fallback={<EmptyState>No enabled boards or archives</EmptyState>}>
        <div class="board-toolbar">
          <Show when={canWrite()}>
            <Button kind="primary" disabled={disabled()} onClick={() => textEdit("Add column", "Column name", { action: "add-column", board: selected()!.id })}>Add column</Button>
          </Show>
          <Show when={canAdmin() && !selected()!.archived}>
            <Button disabled={disabled()} onClick={() => {
              const board = selected()!;
              textEdit("Rename board", "Board name", { action: "enable-board", board: board.id }, board.name);
            }}>Rename board</Button>
            <Button disabled={disabled()} onClick={() => {
              const board = selected()!;
              textEdit("Change card prefix", "Prefix", { action: "set-prefix", board: board.id }, board.prefix);
            }}>Prefix · {selected()!.prefix}</Button>
            <Button disabled={disabled()} onClick={() => command({ action: "disable-board", board: selected()!.id })}>Disable board</Button>
          </Show>
          <Show when={canAdmin() && selected()!.archived}>
            <Button kind="danger" disabled={disabled()} onClick={() => removeArchive(selected()!)}>Delete archive</Button>
          </Show>
        </div>
        <div class="board-content">
          <div class="board-columns" aria-label="Board columns">
            <For each={selected()!.columns} keyed={(column) => column.id}>
              {(column, index) => (
                <section class="board-column">
                  <h2>{column().name}</h2>
                  <Show when={canWrite()}>
                    <div class="board-toolbar">
                      <Button disabled={disabled()} onClick={() => textEdit("Rename column", "Column name",
                        { action: "rename-column", board: selected()!.id, column: column().id }, column().name)}>Rename</Button>
                      <Button disabled={disabled() || index() === 0} title="Move column left" onClick={() =>
                        command({ action: "move-column", board: selected()!.id, column: column().id, before: selected()!.columns[index() - 1]?.id })}><Icon slot="arrow_left" /></Button>
                      <Button disabled={disabled() || index() >= selected()!.columns.length - 1} title="Move column right" onClick={() =>
                        command({ action: "move-column", board: selected()!.id, column: column().id, before: selected()!.columns[index() + 2]?.id })}><Icon slot="arrow_right" /></Button>
                      <Show when={canAdmin() && !column().cards.length}>
                        <Button kind="danger" disabled={disabled()} onClick={() => {
                          const board = selected()!.id;
                          const { id, name } = column();
                          confirmAction("Remove column", `Remove the empty column “${name}”?`, "Remove",
                            () => command({ action: "remove-column", board, column: id }), true);
                        }}>Remove</Button>
                      </Show>
                    </div>
                  </Show>
                  <For each={visibleCards(column().cards)} keyed={(card) => card.id}>
                    {(card) => (
                      <button type="button" class={["board-card", { selected: card().id === selectedCard()?.id }]}
                        onClick={() => select(selected()!.id, card().id)}>
                        <span>{card().key}</span>
                        <strong>{card().title}</strong>
                        <Show when={card().assignee}><span>{card().assignee}</span></Show>
                      </button>
                    )}
                  </For>
                  <Show when={canWrite()}>
                    <Button disabled={disabled()} onClick={() => textEdit("Add card", "Card title", { action: "add-card", board: selected()!.id, column: column().id })}>Add card</Button>
                  </Show>
                </section>
              )}
            </For>
          </div>
          <Show when={selectedCard()?.id} keyed>
            {(_cardId) => (
              <CardDetails board={selected()!} card={selectedCard()!} disabled={disabled()} writable={canWrite()} admin={canAdmin()}
                close={() => select(selected()!.id)} edit={edit} command={command} textEdit={textEdit}
                activate={(kind, target) => {
                  if (kind === "card") {
                    const linked = resolveCard(target);
                    if (linked) select(linked.board.id, linked.card.id);
                  } else if (kind === "task") {
                    openTask(app, target);
                  } else if (sessions().some((session) => session.name === target)) {
                    app.workspace.show("terminal", { session: target });
                  }
                }}
                cardLabel={(target) => resolveCard(target)?.card.key}
                sessionNames={sessions().map(({ name }) => name)} />
            )}
          </Show>
        </div>
      </Show>
    </section>
  );
}

type Edit = (body: BoardChange) => Promise<void>;
type TextEdit = (title: string, label: string, body: BoardChange, initial?: string, multiline?: boolean) => void;

function CardDetails(props: {
  board: ProjectBoard;
  card: BoardCard;
  disabled: boolean;
  writable: boolean;
  admin: boolean;
  close: () => void;
  edit: Edit;
  command: (body: BoardChange) => void;
  textEdit: TextEdit;
  activate: (kind: string, target: string) => void;
  cardLabel: (target: string) => string | undefined;
  sessionNames: string[];
}) {
  const { hub, services: { preferences } } = useApp();
  const layers = useValue(preferences.layers);
  const [confirmError, setConfirmError] = createSignal<string | null>(null);
  const remove = (title: string, message: string, body: BoardChange) => {
    const generation = hub.generation;
    confirmAction(title, message, "Delete", () => {
      if (generation === hub.generation) props.command(body);
      else setConfirmError("Connection changed. Reopen the card before deleting.");
    }, true);
  };
  const ids = () => ({ board: props.board.id, card: props.card.id });
  const column = () => props.board.columns.find((column) => column.cards.some((card) => card.id === props.card.id));
  const position = () => column()?.cards.findIndex((card) => card.id === props.card.id) ?? -1;
  const discussion = createMemo(() => [
    ...props.card.comments.map((comment) => ({ entry: comment, comment: true })),
    ...props.card.activity.map((entry) => ({ entry, comment: false })),
  ].sort((first, second) => Number(second.entry.timestampMs - first.entry.timestampMs)));
  const text = (action: string, title: string, initial: string, multiline = false) =>
    props.textEdit(title, title, { ...ids(), action }, initial, multiline);

  return (
    <aside class="board-detail">
      <header class="board-toolbar">
        <strong>{props.card.key}</strong>
        <Button title="Close card" onClick={props.close}>Close</Button>
      </header>
      <h2>{props.card.title}</h2>
      <Show when={props.card.description}><p class="board-description">{props.card.description}</p></Show>
      <Show when={props.card.assignee}>
        <p>Assigned to <Show when={props.sessionNames.includes(props.card.assignee)} fallback={props.card.assignee}>
          <Button onClick={() => props.activate("session", props.card.assignee)}>{props.card.assignee}</Button>
        </Show></p>
      </Show>
      <Show when={props.writable}>
        <div class="board-toolbar">
          <Button disabled={props.disabled} onClick={() => text("title", "Title", props.card.title)}>Edit title</Button>
          <Button disabled={props.disabled} onClick={() => text("describe", "Description", props.card.description, true)}>Edit description</Button>
          <Button disabled={props.disabled} onClick={() => text("assign", "Assignee", props.card.assignee)}>Assign</Button>
        </div>
        <div class="board-toolbar">
          <fieldset disabled={props.disabled}>
            <Field label="Column"><Select value={() => column()?.id ?? ""} onChange={(destination) =>
              props.command({ ...ids(), action: "move-card", column: destination })}
              options={props.board.columns.map((column) => ({ value: column.id, label: column.name }))} /></Field>
          </fieldset>
          <Button disabled={props.disabled || position() <= 0} onClick={() =>
            props.command({ ...ids(), action: "move-card", column: column()!.id, before: column()!.cards[position() - 1]?.id })}>Move up</Button>
          <Button disabled={props.disabled || position() >= (column()?.cards.length ?? 0) - 1} onClick={() =>
            props.command({ ...ids(), action: "move-card", column: column()!.id, before: column()!.cards[position() + 2]?.id })}>Move down</Button>
        </div>
      </Show>
      <h3>Links</h3>
      <ul class="board-links">
        <For each={props.card.links} keyed={(link) => JSON.stringify([link.kind, link.target])}>
          {(link) => (
            <li class="board-toolbar">
              <span>{link().kind}</span>
              <Show when={link().kind === "url" && /^https?:\/\//i.test(link().target)} fallback={
                <Show when={link().kind === "task" || (link().kind === "card" && props.cardLabel(link().target)) ||
                  (["agent", "session"].includes(link().kind) && props.sessionNames.includes(link().target))} fallback={<span>{link().target}</span>}>
                  <Button onClick={() => props.activate(link().kind, link().target)}>{props.cardLabel(link().target) ?? link().target}</Button>
                </Show>
              }>
                <a href={link().target} target="_blank" rel="noopener noreferrer">{link().target}</a>
              </Show>
              <Show when={props.writable}>
                <Button disabled={props.disabled} onClick={() =>
                  props.command({ ...ids(), action: "unlink", kind: link().kind, text: link().target })}>Detach</Button>
              </Show>
            </li>
          )}
        </For>
      </ul>
      <Show when={props.writable}>
        <Button disabled={props.disabled} onClick={() => {
          const identity = ids();
          openDialog("Attach a link", (close) => <LinkForm close={close} save={(kind, text) => props.edit({ ...identity, action: "link", kind, text })} />);
        }}>Attach link</Button>
      </Show>
      <h3>Discussion and activity</h3>
      <Show when={props.writable}>
        <Button disabled={props.disabled} onClick={() => text("comment", "Post comment", "", true)}>Post comment</Button>
      </Show>
      <ul class="board-feed">
        <For each={discussion()} keyed={(item) => `${item.comment}:${item.entry.id}`}>
          {(item) => (
            <li>
              <strong>{item().entry.author}</strong>
              <Show when={item().entry.timestampMs > 0n}>
                <time>{formatLocal(new Date(Number(item().entry.timestampMs)), layers().device)}</time>
              </Show>
              <p>{item().entry.text}</p>
              <Show when={props.writable && props.admin && item().comment}>
                <Button disabled={props.disabled} onClick={() => props.textEdit("Edit comment", "Comment", {
                  ...ids(), action: "edit-comment", entryId: item().entry.id,
                }, item().entry.text, true)}>Edit comment</Button>
                <Button kind="danger" disabled={props.disabled} onClick={() => remove("Delete comment", "Permanently delete this comment?", {
                  ...ids(), action: "remove-comment", text: String(item().entry.id),
                })}>Delete comment</Button>
              </Show>
            </li>
          )}
        </For>
      </ul>
      <Show when={props.writable && props.admin}>
        <Button kind="danger" disabled={props.disabled} onClick={() => remove("Delete card",
          `Permanently delete “${props.card.title}”?`, { ...ids(), action: "remove-card" })}>Delete card</Button>
      </Show>
      <Status error={confirmError()} />
    </aside>
  );
}

function BoardTextForm(props: {
  label: string;
  initial: string;
  multiline: boolean;
  allowBlank: boolean;
  close: () => void;
  save: (text: string) => Promise<void>;
}) {
  const [draft, setDraft] = createSignal(() => props.initial);
  return (
    <BoardForm close={props.close} valid={() => props.allowBlank || !!draft().trim()} submit={() => props.save(draft())}>
      <Field label={props.label}>
        <Show when={props.multiline} fallback={<TextInput initial={props.initial} onInput={setDraft} />}>
          <TextArea initial={props.initial} onInput={setDraft} />
        </Show>
      </Field>
    </BoardForm>
  );
}

function LinkForm(props: { close: () => void; save: (kind: string, target: string) => Promise<void> }) {
  const app = useApp();
  const [kind, setKind] = createSignal("task");
  const [target, setTarget] = createSignal("");
  const catalog = useValue(app.services.boards.catalog.value);
  const tasks = useValue(app.services.tasks.feed.value);
  const sessions = useValue(app.hub.sessions);
  const scopes = useValue(app.services.projects.scopes);
  onSettled(() => app.services.tasks.retain());

  const knownTargets = () => {
    switch (kind()) {
      case "task": return (tasks() ?? []).map((task) => ({ value: task.id, label: `${task.to} · ${task.body.split("\n")[0]}` }));
      case "card": return (catalog()?.boards ?? []).flatMap((board) => board.columns.flatMap((column) =>
        column.cards.map((card) => ({ value: card.id, label: `${card.key} · ${card.title}` }))));
      case "session": return sessions().map((session) => ({ value: session.name, label: session.label || session.name }));
      case "worktree": return scopes().map((scope) => ({ value: scope.root, label: scope.label }));
      default: return [];
    }
  };
  return (
    <BoardForm close={props.close} valid={() => !!target().trim()} submit={() => props.save(kind(), target().trim())}>
      <Field label="Kind">
        <Select value={kind} onChange={(value) => {
          setKind(value);
          setTarget("");
        }} options={["task", "session", "card", "worktree", "branch", "file", "url"].map((value) => ({ value, label: value }))} />
      </Field>
      <Show when={knownTargets().length}>
        <Field label="Available targets">
          <Select value={target} onChange={setTarget} options={[{ value: "", label: "Choose…" }, ...knownTargets()]} />
        </Field>
      </Show>
      <Field label="Target"><TextInput initial={target()} onInput={setTarget} /></Field>
    </BoardForm>
  );
}

function EnableBoard(props: {
  projects: { value: string; label: string }[];
  close: () => void;
  save: (board: string, name: string, prefix: string) => Promise<void>;
}) {
  const [project, setProject] = createSignal("");
  const [name, setName] = createSignal("");
  const [prefix, setPrefix] = createSignal("");
  return (
    <BoardForm close={props.close} valid={() => !!(project() && name().trim())} submit={() => props.save(project(), name().trim(), prefix().trim())}>
      <Field label="Project"><Select value={project} onChange={setProject}
        options={[{ value: "", label: "Choose a project" }, ...props.projects]} /></Field>
      <Field label="Board name"><TextInput onInput={setName} /></Field>
      <Field label="Prefix" hint="Optional"><TextInput onInput={setPrefix} /></Field>
    </BoardForm>
  );
}

function BoardForm(props: { close: () => void; valid: () => boolean; submit: () => Promise<void>; children: import("@solidjs/web").JSX.Element }) {
  const { hub } = useApp();
  const generation = hub.generation;
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  return (
    <form class="board-form" onSubmit={async (e) => {
      e.preventDefault();
      if (busy() || !props.valid()) return;
      setBusy(true);
      setError(null);
      try {
        requireConnection(hub, generation);
        await props.submit();
        props.close();
      } catch (error) {
        setError(describeError(error));
      } finally {
        setBusy(false);
      }
    }}>
      <fieldset disabled={busy()}>
        {props.children}
        <footer class="dialog-actions">
          <Button onClick={props.close}>Cancel</Button>
          <Button type="submit" kind="primary" disabled={!props.valid()}>Save</Button>
        </footer>
      </fieldset>
      <Status busy={busy()} error={error()} />
    </form>
  );
}

export const boardView: ViewDefinition = { id: "board", title: () => "Board", component: BoardView };
