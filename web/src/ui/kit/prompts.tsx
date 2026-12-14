//! Standard dialogs: alert, confirm, one-line text, file name and daemon directory browse.
//!
//! Callers own field meaning and actions; these
//! own layout, Enter to accept, validation display and submit state.

import { createSignal, For, onSettled, Show } from "solid-js";
import type { Hub } from "../../hub/hub";
import { describeError } from "../../protocol/wire";
import { ExternalLink } from "./ExternalLink";
import { Button, Checkbox, Status, TextInput } from "./Fields";
import { fileNameError } from "./fileNames";
import { openDialog } from "./overlay";
import { FormActions, useSubmission } from "./submission";

export interface AlertOptions {
  title?: string;
  message: string;
  /** The accept button; Enter runs it. Default "OK". */
  primary?: string;
  onPrimary?: () => void;
  /** An optional left-hand button that dismisses, e.g. "Cancel". */
  secondary?: string;
  onSecondary?: () => void;
  danger?: boolean;
  /** An optional checkbox beside the actions, such as "Don't ask again". */
  checkbox?: { label: string; onChange(value: boolean): void };
  /** An optional link under the message, such as a troubleshooting page. */
  link?: { href: string; label: string };
}

/** Informational message or question. The message scrolls when long. */
export function showAlert(options: AlertOptions): () => void {
  return openDialog(
    options.title ?? "SlopWorld",
    (close) => {
      const [checked, setChecked] = createSignal(false);
      const accept = () => {
        close();
        options.onPrimary?.();
      };
      return (
        <div
          class="alert"
          onKeyDown={(e) => {
            if (e.key === "Enter" && !(e.target as HTMLElement).matches("button")) {
              e.preventDefault();
              accept();
            }
          }}
        >
          <p class="dialog-message alert-message">{options.message}</p>
          <Show when={options.link}>
            {(link) => (
              <p class="dialog-message">
                <ExternalLink href={link().href}>{link().label}</ExternalLink>
              </p>
            )}
          </Show>
          <Show when={options.checkbox}>
            {(box) => (
              <Checkbox
                label={box().label}
                checked={checked}
                onChange={(value) => {
                  setChecked(value);
                  box().onChange(value);
                }}
              />
            )}
          </Show>
          <footer class="dialog-actions">
            <Show when={options.secondary}>
              <Button
                kind="plain"
                onClick={() => {
                  close();
                  options.onSecondary?.();
                }}
              >
                {options.secondary}
              </Button>
            </Show>
            <span class="dialog-actions-gap" />
            <Button kind={options.danger ? "danger" : "primary"} onClick={accept}>
              {options.primary ?? "OK"}
            </Button>
          </footer>
        </div>
      );
    },
    { closable: false, resizable: true, minSize: { width: 360, height: 180 } },
  );
}

/** Confirm / Cancel. Destructive actions get the danger button. */
export function confirmDialog(message: string, confirmed: () => void, destructive = false): () => void {
  return showAlert({
    title: "Confirm",
    message,
    primary: "Confirm",
    onPrimary: confirmed,
    secondary: "Cancel",
    danger: destructive,
  });
}

/** Confirmation whose action may fail and be retried from the same dialog. */
export function confirmSubmission(title: string, message: string, run: () => Promise<void>): void {
  openDialog(title, (close) => {
    const submit = useSubmission();
    return (
      <form
        class="text-form"
        aria-busy={submit.busy() ? "true" : "false"}
        onSubmit={(event) => {
          event.preventDefault();
          void submit.run(run, close);
        }}
      >
        <p class="dialog-message">{message}</p>
        <FormActions close={close} busy={submit.busy()} error={submit.error()} submit={title} danger />
      </form>
    );
  });
}

export interface TextPromptOptions {
  title: string;
  /** A dim note above the field. */
  note?: string;
  initial?: string;
  placeholder?: string;
  /** The accept button. Default "Save". */
  action?: string;
  monospace?: boolean;
  /** A message when the value is unacceptable; checked on accept. */
  validate?(value: string): string | null;
  /**
   * Apply the value. A returned promise keeps the dialog open and disabled until it
   * settles; a rejection is shown and the form kept (`Dialog submit state`).
   */
  submit(value: string): void | Promise<void>;
}

/** One-line text form: note, field, error row, Cancel and an action. */
export function promptText(options: TextPromptOptions): () => void {
  return openDialog(options.title, (close) => <TextForm options={options} close={close} />);
}

function TextForm(props: { options: TextPromptOptions; close: () => void }) {
  const [error, setError] = createSignal<string | null>(null);
  const submit = useSubmission();
  // The field binds this draft: a seed-only `initial` would overwrite typed text while
  // busy (`disabled` shares the binding) and diverge from what submits.
  const [draft, setDraft] = createSignal(props.options.initial ?? "");
  const accept = () => {
    const text = draft();
    const problem = props.options.validate?.(text) ?? null;
    setError(problem);
    if (problem !== null) return;
    void submit.run(async () => props.options.submit(text), props.close);
  };
  return (
    <form
      class="text-form"
      aria-busy={submit.busy() ? "true" : "false"}
      onSubmit={(e) => {
        e.preventDefault();
        void accept();
      }}
    >
      <Show when={props.options.note}>
        <p class="dialog-note">{props.options.note}</p>
      </Show>
      <TextInput
        value={draft()}
        placeholder={props.options.placeholder}
        monospace={props.options.monospace}
        disabled={submit.busy()}
        autofocus
        onInput={(text) => {
          setDraft(text);
          if (error()) setError(null);
        }}
      />
      <Status busy={submit.busy()} error={error() ?? submit.error()} />
      <footer class="dialog-actions">
        <Button onClick={props.close} disabled={submit.busy()}>
          Cancel
        </Button>
        <span class="dialog-actions-gap" />
        <Button kind="primary" type="submit" disabled={submit.busy()}>
          {props.options.action ?? "Save"}
        </Button>
      </footer>
    </form>
  );
}

/** Ask for one path component; the caller's row decides the operation. */
export function promptFileName(
  title: string,
  initial: string,
  done: (name: string) => void | Promise<void>,
): () => void {
  return promptText({ title, initial, validate: fileNameError, submit: (name) => done(name.trim()) });
}

/**
 * Pick a directory on the daemon's host: the client may not see the
 * host filesystem, so the daemon lists it. Filter is case-sensitive and server-side.
 */
export function browseDirectory(hub: Hub, start: string, pick: (path: string) => void): () => void {
  return openDialog("Choose a directory", (close) => <BrowseForm hub={hub} start={start} close={close} pick={pick} />, {
    resizable: true,
  });
}

/** Read-only daemon directory explorer. */
interface Listing {
  path: string;
  parent?: string;
  dirs: readonly string[];
  files: readonly string[];
  truncated: boolean;
}

function BrowseForm(props: { hub: Hub; start: string; close: () => void; pick?: (path: string) => void }) {
  const [listing, setListing] = createSignal<Listing | null>(null);
  const [pending, setPending] = createSignal(true);
  const [error, setError] = createSignal<string | null>(null);
  let filter = "";
  let filterInput!: HTMLInputElement;
  // Only the newest request may publish; a failed one keeps the committed listing.
  let generation = 0;
  const endpoint = props.hub.endpointIdentity.get();

  const load = async (path: string, keepFilter = false) => {
    if (props.hub.endpointIdentity.get() !== endpoint) {
      setListing(null);
      setPending(false);
      setError("The daemon endpoint changed. Reopen the directory.");
      return;
    }
    if (!keepFilter) {
      filter = "";
      if (filterInput) filterInput.value = "";
    }
    const mine = ++generation;
    const connection = props.hub.generation;
    const current = () => mine === generation && connection === props.hub.generation;
    setPending(true);
    setError(null);
    try {
      const result = await props.hub.call("browse", "GET", { query: { path, filter, files: !props.pick } });
      if (!current()) return;
      if (!result?.path) throw new Error("The daemon returned no directory path.");
      setListing({
        path: result.path,
        parent: result.parent || undefined,
        dirs: result.dirs,
        files: result.files,
        truncated: result.truncated,
      });
    } catch (failure) {
      if (!current()) return;
      setError(describeError(failure));
    } finally {
      if (mine === generation) setPending(false);
    }
  };
  onSettled(() => {
    void load(props.start);
    return () => void generation++;
  });
  const join = (base: string, name: string) => `${base.replace(/\/+$/, "")}/${name}`;
  const filterCurrent = () => {
    const path = listing()?.path;
    if (path && !pending()) void load(path, true);
  };
  const useCurrent = () => {
    const path = listing()?.path;
    if (!path || pending() || props.hub.endpointIdentity.get() !== endpoint) return;
    props.close();
    props.pick?.(path);
  };

  return (
    <div class="browse-dialog">
      <div class="browse-path mono" title={listing()?.path}>
        {listing()?.path ?? (pending() ? "Loading" : (error() ?? "No directory selected"))}
      </div>
      <form
        class="browse-filter"
        onSubmit={(e) => {
          e.preventDefault();
          if (props.pick) useCurrent();
          else filterCurrent();
        }}
      >
        <input
          ref={filterInput}
          class="input"
          placeholder="Filter"
          spellcheck={false}
          autocomplete="off"
          autofocus
          onInput={(e) => (filter = e.currentTarget.value)}
        />
        <Button onClick={filterCurrent} disabled={pending() || !listing()}>
          Filter
        </Button>
      </form>
      <p class={["dialog-note", { error: !!error() }]}>
        {error() ??
          (listing()?.truncated
            ? "More directories exist. Filter by name to find omitted entries."
            : "Filter by directory name (case-sensitive). Clear it to show all names.")}
      </p>
      <div class="browse-list" role="group" aria-label="Directories" aria-busy={pending() ? "true" : "false"}>
        <Show when={!pending()}>
          <Show when={listing()?.parent}>
            {(parent) => (
              <button type="button" class="browse-entry" onClick={() => void load(parent())}>
                ..
              </button>
            )}
          </Show>
          <For each={listing()?.dirs ?? []}>
            {(dir) => (
              <button type="button" class="browse-entry" onClick={() => void load(join(listing()!.path, dir))}>
                {dir}
              </button>
            )}
          </For>
        </Show>
      </div>
      <Show when={!props.pick}>
        <ul class="browse-files">
          <For each={listing()?.files ?? []}>{(file) => <li>{file}</li>}</For>
        </ul>
      </Show>
      <footer class="dialog-actions">
        <Button onClick={props.close}>{props.pick ? "Cancel" : "Close"}</Button>
        <span class="dialog-actions-gap" />
        <Show when={props.pick}>
          <Button kind="primary" disabled={pending() || !listing()} onClick={useCurrent}>
            Use this directory
          </Button>
        </Show>
      </footer>
    </div>
  );
}
