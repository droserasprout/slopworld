import { createEffect, createSignal, Show } from "solid-js";
import { useApp } from "../../app/context";
import { requireConnection } from "../../app/services/connection";
import { runnableLibraryItem } from "../../app/services/library";
import type { LibraryItem } from "../../protocol/gen/slopworld_pb";
import type { RequestOf } from "../../protocol/rpc";
import { describeError } from "../../protocol/wire";
import { Button, EmptyState, Field, Select, Status } from "../../ui/kit/Fields";
import { confirmAction, openDialog } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import type { ViewDefinition, ViewProps } from "../registry";
import { editLibraryItem, libraryKinds, timerDate } from "./LibraryEditor";
import "./library.css";

function LibraryView(props: ViewProps) {
  const app = useApp();
  const service = app.services.library;
  const items = useValue(service.items.value);
  const loading = useValue(service.items.loading);
  const error = useValue(service.items.error);
  createEffect(() => props.visible(), (visible) => visible ? service.watch() : undefined);

  return (
    <section class="library-detail">
      <Status busy={loading()} error={error()} />
      <Show when={items()?.find((item) => item.name === props.pane.props.name)?.name} keyed
        fallback={<Show when={items() && !loading()}><EmptyState>This Library item is unavailable</EmptyState></Show>}>
        {(name) => <LibraryItemDetail item={items()!.find((item) => item.name === name)!}
          renamed={(next) => app.workspace.setProps(props.pane.id, { name: next })} />}
      </Show>
    </section>
  );
}

function LibraryItemDetail(props: { item: LibraryItem; renamed: (name: string) => void }) {
  const app = useApp();
  const service = app.services.library;
  const busy = useValue(service.busy);
  const connection = useValue(app.hub.status);
  const [running, setRunning] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  let admitting = false;
  const action = async (run: () => Promise<void>) => {
    if (admitting) return;
    admitting = true;
    setRunning(true);
    setError(null);
    try {
      await run();
    } catch (error) {
      setError(describeError(error));
    } finally {
      admitting = false;
      setRunning(false);
    }
  };
  const disabled = () => running() || busy() || connection().kind !== "connected";
  const launch = async (item: LibraryItem, where: RequestOf<"libraryItemRun", "POST">) => {
    const generation = requireConnection(app.hub);
    const name = await service.run(item.name!, where);
    const catalog = app.services.sessions.catalog;
    await catalog.refresh();
    requireConnection(app.hub, generation);
    if (catalog.error.get() || !catalog.value.get()?.some((session) => session.name === name)) {
      throw new Error(`The daemon started “${name}”. Check the Agents sidebar for the session.`);
    }
    app.workspace.open("terminal", { session: name }, { reuseBy: ["session"] });
  };
  const runItem = () => {
    const item = props.item;
    if (item.kind === "timer") {
      void action(() => service.runTimer(item.name!));
    } else if (item.link === "ask") {
      openDialog(`Run ${item.name}`, (close) => <RunForm close={close} run={(where) => launch(item, where)} />);
    } else {
      void action(() => launch(item, {}));
    }
  };

  return (
    <>
      <header>
        <p class="library-category">{libraryKinds.find(({ value }) => value === props.item.kind)?.label}</p>
        <h2>{props.item.name}</h2>
      </header>
      <div class="library-actions">
        <Show when={runnableLibraryItem(props.item)}>
          <Button kind="primary" disabled={disabled()} onClick={runItem}>{props.item.kind === "timer" ? "Run now" : "Run"}</Button>
        </Show>
        <Show when={props.item.kind === "prompt"}>
          <Button disabled={disabled()} onClick={() => {
            const name = props.item.name!;
            openDialog("Insert prompt", (close) => <PromptDestination close={close} name={name} />);
          }}>Insert into terminal</Button>
        </Show>
        <Show when={props.item.timer}>
          <Button disabled={disabled()} onClick={() => {
            const item = props.item;
            if (!item.timer) return;
            void action(() => service.save({ ...item, timer: { ...item.timer!, enabled: !item.timer!.enabled } }, item.name));
          }}>{props.item.timer!.enabled ? "Disable" : "Enable"}</Button>
        </Show>
        <Button disabled={disabled()} onClick={() => editLibraryItem(props.item, false, props.renamed)}>Edit</Button>
        <Button disabled={disabled()} onClick={() => editLibraryItem(props.item, true)}>Duplicate</Button>
        <Show when={!props.item.builtin}>
          <Button kind="danger" disabled={disabled()} onClick={() => {
            const { name } = props.item;
            const generation = app.hub.generation;
            confirmAction("Remove Library item", `Remove “${name}” from the Library?`, "Remove",
              () => void action(async () => {
                requireConnection(app.hub, generation);
                await service.remove(name!);
              }), true);
          }}>Remove</Button>
        </Show>
      </div>
      <Status busy={running()} error={error()} />
      <Show when={props.item.timer} fallback={
        <>
          <pre class="library-content">{props.item.kind === "fa" ? props.item.command : props.item.text}</pre>
          <Show when={props.item.project || props.item.agentTemplate || props.item.host}>
            <p>{[props.item.host ? "Host" : props.item.agentTemplate, props.item.project].filter(Boolean).join(" · ")}</p>
          </Show>
        </>
      }>
        <dl class="library-timer">
          <dt>State</dt><dd>{props.item.timerStatus?.state || (props.item.timer!.enabled ? "Enabled" : "Disabled")}</dd>
          <dt>Schedule</dt><dd>{props.item.timer!.schedule} {props.item.timer!.trigger === "calendar" ? props.item.timer!.timezone : ""}</dd>
          <dt>Action</dt><dd>{props.item.timer!.shell || props.item.timer!.prompt}</dd>
          <Show when={(props.item.timerStatus?.nextAt ?? 0n) > 0n}>
            <dt>Next run</dt><dd>{timerDate(props.item.timerStatus!.nextAt)}</dd>
          </Show>
          <Show when={(props.item.timerStatus?.lastAt ?? 0n) > 0n}>
            <dt>Last run</dt><dd>{timerDate(props.item.timerStatus!.lastAt)} {props.item.timerStatus?.outcome}</dd>
          </Show>
        </dl>
      </Show>
    </>
  );
}

function RunForm(props: { close: () => void; run: (where: RequestOf<"libraryItemRun", "POST">) => Promise<void> }) {
  const app = useApp();
  const scopes = useValue(app.services.projects.scopes);
  const [destination, setDestination] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const generation = app.hub.generation;
  let pending = false;
  return (
    <form class="library-form" onSubmit={async (event) => {
      event.preventDefault();
      const selected = destination();
      if (pending || !selected) return;
      pending = true;
      setBusy(true);
      setError(null);
      try {
        requireConnection(app.hub, generation);
        const scope = scopes().find(({ key }) => key === selected);
        if (!scope && selected !== "temp") throw new Error("This checkout is no longer available.");
        await props.run(scope ? { project: scope.project, worktree: scope.worktree } : { temp: true });
        props.close();
      } catch (error) {
        setError(describeError(error));
      } finally {
        pending = false;
        setBusy(false);
      }
    }}>
      <fieldset disabled={busy()}>
        <Field label="Run in">
          <Select value={destination} onChange={setDestination} options={[
            { value: "", label: "Choose…" }, { value: "temp", label: "Temporary project" },
            ...scopes().map((scope) => ({ value: scope.key, label: scope.label })),
          ]} />
        </Field>
        <footer class="dialog-actions">
          <Button onClick={props.close}>Cancel</Button>
          <Button type="submit" kind="primary" disabled={!destination()}>Run</Button>
        </footer>
      </fieldset>
      <Status busy={busy()} error={error()} />
    </form>
  );
}

function PromptDestination(props: { close: () => void; name: string }) {
  const app = useApp();
  const sessions = useValue(app.hub.sessions);
  const [destination, setDestination] = createSignal("");
  const [error, setError] = createSignal<string | null>(null);
  const generation = app.hub.generation;
  return (
    <form class="library-form" onSubmit={(event) => {
      event.preventDefault();
      const session = sessions().find(({ name, runtime }) => name === destination() && runtime?.alive);
      if (!session) return;
      try {
        requireConnection(app.hub, generation);
        app.services.library.pastePrompt(props.name, session.name);
        app.workspace.open("terminal", { session: session.name }, { reuseBy: ["session"] });
        props.close();
      } catch (error) {
        setError(describeError(error));
      }
    }}>
      <Field label="Terminal">
        <Select value={destination} onChange={setDestination} options={[
          { value: "", label: "Choose…" },
          ...sessions().filter(({ runtime }) => runtime?.alive).map(({ name, label }) => ({ value: name, label: label || name })),
        ]} />
      </Field>
      <footer class="dialog-actions">
        <Button onClick={props.close}>Cancel</Button>
        <Button type="submit" kind="primary" disabled={!destination()}>Insert prompt</Button>
      </footer>
      <Status error={error()} />
    </form>
  );
}

export const libraryView: ViewDefinition = {
  id: "library-item", title: ({ name }) => name || "Library item", component: LibraryView,
};
