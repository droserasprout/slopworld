//! Scoped file reader. Request identity follows the persisted checkout and relative path.

import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { baseName, isImage, isMarkdown } from "../../app/services/files";
import { writeClipboard } from "../../platform/clipboard";
import { describeError } from "../../protocol/wire";
import { parseLine } from "../../terminal/sgr";
import { css, defaultTheme } from "../../terminal/theme";
import { Button, Select, Status } from "../../ui/kit/Fields";
import { showNotice } from "../../ui/kit/notice";
import { type MenuItem, openMenu } from "../../ui/kit/overlay";
import { useValue } from "../../ui/reactive";
import { type CodeHighlighter, MarkdownPreview } from "../markdown/MarkdownPreview";
import type { ViewDefinition, ViewProps } from "../registry";
import { codeTheme } from "./codeTheme";
import { type ImageSize, ReaderImage } from "./ReaderImage";
import { readerRevisions } from "./readerRefresh";
import { parseLineTarget } from "./targets";
import "./reader.css";

export const readerView: ViewDefinition = {
  id: "reader",
  icon: "markdown_preview",
  title: (props) => baseName(props.path ?? "") || "File",
  tooltip: (props) => props.path ?? "",
  component: ReaderView,
};

function ReaderView(props: ViewProps) {
  const app = useApp();
  const {
    hub,
    workspace,
    services: { projects, files, preferences },
  } = app;
  const scopes = useValue(projects.knownScopes);
  const catalog = useValue(projects.catalog.value);
  const generation = useValue(projects.acceptedGeneration);
  const connection = useValue(hub.status);
  const path = () => props.pane.props.path ?? "";
  const scope = () => scopes().find(({ key }) => key === props.pane.props.scope);
  // The file this pane reads: a catalog push with the same checkout and path is no change.
  const reading = createMemo(
    () => {
      const current = scope();
      return { scope: current, path: path(), key: JSON.stringify([current?.root, current?.key, path()]) };
    },
    { equals: (a, b) => a.key === b.key },
  );
  const [data, setData] = createSignal<{ text: string } | { image: Uint8Array }>();
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [revision, setRevision] = createSignal(0);
  const revisions = useValue(readerRevisions);
  // The file watcher's count for this pane: a changed file reloads it like Reload does.
  const changed = createMemo(() => revisions().get(props.pane.id) ?? 0);
  const [source, setSource] = createSignal(false);
  const layers = useValue(preferences.layers);
  const [highlighted, setHighlighted] = createSignal<string>();
  const [highlightError, setHighlightError] = createSignal("");
  const themes = useValue(files.themes.value);
  // Memos, so an unrelated preference write (pane focus, layout) does not re-highlight
  // and rebuild the document under the reader's selection.
  const engine = createMemo(() => themes()?.engine ?? "");
  const theme = createMemo(() => {
    const value = layers().shared[`codeTheme/${engine()}`];
    return typeof value === "string" && themes()?.themes.includes(value) ? value : "";
  });
  const online = createMemo(() => !!connection().kind && hub.connected);
  const themeError = useValue(files.themes.error);
  const themePath = createMemo(() => !isImage(path()));
  const [actualSize, setActualSize] = createSignal(false);
  const [imageSize, setImageSize] = createSignal<ImageSize>();
  let content!: HTMLDivElement;

  /** Selection commands over the document text. */
  function textMenu(event: MouseEvent): void {
    const text = content.querySelector<HTMLElement>(".reader-source, .markdown-reader");
    if (!text) return;
    event.preventDefault();
    const copy = (value: string) => () =>
      void writeClipboard(hub.transport.kind, "clipboard", value).catch(() =>
        showNotice("Could not copy to the clipboard", "danger"),
      );
    const selection = window.getSelection();
    const selected =
      selection && !selection.isCollapsed && text.contains(selection.anchorNode) ? selection.toString() : "";
    const items: MenuItem[] = [
      { label: "Copy", disabled: !selected, run: copy(selected) },
      {
        label: "Select all",
        run: () => {
          const range = document.createRange();
          range.selectNodeContents(text);
          window.getSelection()?.removeAllRanges();
          window.getSelection()?.addRange(range);
        },
      },
    ];
    // A link's own address, which the browser menu this replaces would have offered.
    const link = (event.target as Element | null)?.closest?.("a[href]");
    const href = link && text.contains(link) ? ((link as HTMLAnchorElement).getAttribute("href") ?? "") : "";
    if (href && !href.startsWith("#")) items.push({ label: "Copy link address", run: copy(href) });
    openMenu(event.clientX, event.clientY, items);
  }

  createEffect(themePath, (plain) => (plain ? files.themes.retain() : undefined));

  createEffect(
    () => [reading(), revision(), changed(), connection().kind, generation()] as const,
    ([reading], previous) => {
      const { scope, path } = reading;
      const generation = hub.generation;
      let current = true;
      const active = () => current && generation === hub.generation;
      // Keep the current document through a reload of the same path.
      if (reading.key !== previous?.[0].key) {
        setData(undefined);
        setSource(false);
        setActualSize(false);
      }
      setError("");
      if (!scope || !path || !hub.connected || projects.acceptedGeneration.get() !== generation) {
        setBusy(false);
        return;
      }
      setBusy(true);
      const location = { scope, path };
      const read = isImage(path)
        ? files.image(location).then((image) => ({ image }))
        : files.text(location).then((text) => ({ text }));
      void read
        .then(
          (result) => {
            if (active()) setData(result);
          },
          (failure: unknown) => {
            if (active()) setError(describeError(failure));
          },
        )
        .finally(() => {
          if (active()) setBusy(false);
        });
      return () => {
        current = false;
      };
    },
  );

  const text = () => {
    const content = data();
    return content && "text" in content ? content.text : undefined;
  };
  const readerLine = () => parseLineTarget(props.pane.props.line ?? "");
  const markdown = () => isMarkdown(path()) && !source() && !readerLine();
  createEffect(
    () => [text(), theme(), engine(), reading(), connection().kind, markdown()] as const,
    ([text, theme, engine, { path }, , markdown]) => {
      setHighlighted(undefined);
      setHighlightError("");
      if (!text || markdown || !hub.connected) return;
      let current = true;
      const generation = hub.generation;
      const name = baseName(path);
      const language = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1) : name.toLowerCase();
      void files.highlight({ text, language, engine, theme: codeTheme(engine, theme) }).then(
        (value) => {
          if (current && generation === hub.generation && value) setHighlighted(value);
        },
        (failure: unknown) => {
          if (current && generation === hub.generation) setHighlightError(describeError(failure));
        },
      );
      return () => {
        current = false;
      };
    },
  );

  /** Fenced code in Markdown uses the reader's engine and theme. */
  const highlightFence = createMemo((): CodeHighlighter | undefined => {
    const chosenEngine = engine();
    const chosen = theme();
    if (!online()) return undefined;
    return (text, language) =>
      files
        .highlight({ text, language, engine: chosenEngine, theme: codeTheme(chosenEngine, chosen) })
        .then((value) => value || undefined);
  });

  function jump(line: number): void {
    const last = content.querySelector<HTMLElement>(".reader-line:last-child");
    const row = content.querySelector<HTMLElement>(`[data-line="${line}"]`) ?? last;
    if (row) row.scrollIntoView({ block: "center" });
  }

  createEffect(
    () => [readerLine(), data(), props.visible()] as const,
    ([line, data, visible]) => {
      if (!line || !data || !visible) return;
      const frame = requestAnimationFrame(() => jump(line));
      return () => cancelAnimationFrame(frame);
    },
  );

  function submitLine(raw: string): void {
    const line = parseLineTarget(raw.replace(/^:/, ""));
    if (!line) return;
    workspace.setProps(props.pane.id, { ...props.pane.props, line: String(line) });
    setSource(true);
    if (!markdown()) jump(line);
  }

  const imageBytes = () => {
    const content = data();
    return content && "image" in content ? content.image : undefined;
  };
  const target = () => {
    const current = scope();
    return current ? { scope: current, path: path() } : undefined;
  };

  return (
    <section class="file-reader">
      <header class="browse-toolbar reader-toolbar">
        <span class="reader-path" title={path()}>
          {path()}
        </span>
        <Show when={isMarkdown(path())}>
          <Button
            onClick={() => {
              if (markdown()) setSource(true);
              else {
                workspace.setProps(props.pane.id, { ...props.pane.props, line: "" });
                setSource(false);
              }
            }}
          >
            {markdown() ? "View source" : "Preview"}
          </Button>
        </Show>
        <Show when={isImage(path()) && imageBytes()}>
          <Button onClick={() => setActualSize((value) => !value)}>{actualSize() ? "Fit" : "100%"}</Button>
          <Show when={imageSize()}>
            {(size) => (
              <span class="reader-dimensions">
                {size().width} × {size().height}
              </span>
            )}
          </Show>
        </Show>
        <Show when={!isImage(path()) && !markdown()}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              submitLine(String(new FormData(e.currentTarget).get("line")));
            }}
          >
            <input class="input reader-line-input" name="line" aria-label="Jump to line" placeholder=":line" />
          </form>
          <Show when={themes()?.themes.length}>
            <label class="reader-theme">
              Theme
              <Select
                value={theme}
                onChange={(value) => preferences.set("shared", `codeTheme/${engine()}`, value)}
                options={[
                  { value: "", label: "Default" },
                  ...(themes()?.themes ?? []).map((name) => ({ value: name, label: name })),
                ]}
              />
            </label>
          </Show>
        </Show>
        <Button onClick={() => setRevision((value) => value + 1)}>Reload</Button>
      </header>
      <Status busy={busy()} error={error() || (catalog() && !scope() ? "Checkout unavailable." : "")} />
      <Show when={!markdown() && !isImage(path()) && (highlightError() || themeError())}>
        <div class="reader-notice">Syntax highlighting unavailable. {highlightError() || themeError()}</div>
      </Show>
      <div class="reader-body" ref={content} onContextMenu={textMenu}>
        <Show when={imageBytes()}>
          {(bytes) => (
            <ReaderImage
              bytes={bytes()}
              name={baseName(path())}
              actualSize={actualSize()}
              onToggle={() => setActualSize((value) => !value)}
              onSize={setImageSize}
            />
          )}
        </Show>
        <Show when={text() !== undefined}>
          <Show
            when={markdown() && target()}
            fallback={
              <SourceText
                text={text() ?? ""}
                highlighted={highlighted()}
                line={readerLine()}
                numbers={layers().shared.codeLineNumbers !== false}
              />
            }
          >
            <MarkdownPreview
              text={text() ?? ""}
              target={target()!}
              source={props.pane.props.source ?? "files"}
              highlight={highlightFence()}
            />
          </Show>
        </Show>
      </div>
    </section>
  );
}

export function SourceText(props: { text: string; highlighted?: string; line?: number; numbers: boolean }) {
  const raw = createMemo(() => props.text.split(/\r?\n/));
  const colored = createMemo(() => props.highlighted?.split(/\r?\n/).map((line) => parseLine(line, defaultTheme)));
  return (
    <pre class="reader-source">
      <For each={raw()} keyed={false}>
        {(text, index) => {
          const runs = () => {
            const line = colored()?.[index];
            return line?.map((run) => run.text).join("") === text() ? line : undefined;
          };
          return (
            <span class={["reader-line", { "reader-current-line": props.line === index + 1 }]} data-line={index + 1}>
              <Show when={props.numbers}>
                <span class="reader-number" aria-hidden="true">
                  {index + 1}
                </span>
              </Show>
              <code>
                <Show when={runs()} fallback={text()}>
                  <For each={runs()}>
                    {(run) => (
                      <span
                        style={{
                          color: run.fg === defaultTheme.fg ? undefined : css(run.fg),
                          "font-weight": run.bold ? "bold" : undefined,
                        }}
                      >
                        {run.text}
                      </span>
                    )}
                  </For>
                </Show>
                {"\n"}
              </code>
            </span>
          );
        }}
      </For>
    </pre>
  );
}
