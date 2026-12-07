//! Code appearance: daemon commands and per-engine display preferences share a draft.

import { createEffect, createMemo, createSignal } from "solid-js";
import { useApp } from "../../../app/context";
import type { HighlightThemes } from "../../../protocol/gen/slopworld_pb";
import { describeError } from "../../../protocol/wire";
import { Status } from "../../../ui/kit/Fields";
import { useValue } from "../../../ui/reactive";
import { codeTheme } from "../../readers/codeTheme";
import { offerReaderRestart } from "../../readers/hostReaders";
import { SourceText } from "../../readers/ReaderView";
import { Preview } from "../AppearanceControls";
import { type ConfigField, DaemonForm, daemonSettings } from "../ConfigPage";
import { options } from "../controls";

const sample = `// Preview the selected syntax theme.
fn greet(name: &str) -> String {
    format!("Hello, {name}!")
}`;
const themesFor = ["highlight", "pygments", "bat"];

export function Reader() {
  const app = useApp();
  const {
    hub,
    services: { files, preferences },
  } = app;
  const state = daemonSettings(hub);
  const draft = state.draft("code");
  const values = useValue(draft.values);
  const config = useValue(state.config.value);
  const layers = useValue(preferences.layers);
  const status = useValue(hub.status);
  const [themes, setThemes] = createSignal<HighlightThemes>();
  const [color, setColor] = createSignal<string>();
  const [error, setError] = createSignal("");
  const [previewError, setPreviewError] = createSignal("");
  const command = createMemo(() => (status().kind === "connected" ? values()["commands.highlighter"] : undefined));
  const pager = createMemo(() => values()["commands.pager"]);
  const engine = createMemo(() => themes()?.engine ?? "");
  const selectedTheme = createMemo(() => values()[`codeTheme/${engine()}`] ?? "");
  const request = <T,>(loading: Promise<T>, publish: (value: T) => void, fail: (message: string) => void) => {
    let current = true;
    const generation = hub.generation;
    void loading.then(
      (value) => {
        if (current && generation === hub.generation) publish(value);
      },
      (error) => {
        if (current && generation === hub.generation) fail(describeError(error));
      },
    );
    return () => {
      current = false;
    };
  };
  createEffect(command, (next) => {
    setThemes(undefined);
    setError("");
    if (!next) return;
    return request(files.highlightThemes(next), setThemes, (message) => {
      setError(message);
      setThemes(undefined);
    });
  });
  createEffect(
    () => [command(), themes(), selectedTheme(), error()] as const,
    ([next, catalog, theme, catalogError]) => {
      setColor(undefined);
      setPreviewError("");
      if (!next || (!catalog && !catalogError)) return;
      const tool = catalog?.engine ?? "";
      return request(
        files.highlight({
          text: sample,
          language: "rs",
          command: next,
          engine: tool,
          theme: codeTheme(tool, theme),
        }),
        setColor,
        setPreviewError,
      );
    },
  );
  const autoLabel = (key: "pager" | "highlighter") => {
    const command = config()?.metadata?.autoCommands?.[key];
    return command ? `Auto (${command})` : "Auto";
  };
  const fields = (): readonly ConfigField[] => [
    {
      path: "codeMirror",
      label: "Use CodeMirror for View, Diff and Edit",
      kind: "boolean",
      local: true,
      factoryValue: () => "false",
      read: () => String(layers().shared.codeMirror === true),
    },
    {
      path: "commands.pager",
      label: "Pager",
      custom: true,
      options: options(
        ["auto", autoLabel("pager")],
        ["bat --paging=always", "bat"],
        ["moor", "moor"],
        ["less", "less"],
        ["more", "more"],
      ),
    },
    {
      path: "commands.highlighter",
      label: "Syntax highlighter",
      custom: true,
      options: options(
        ["auto", autoLabel("highlighter")],
        ["highlight --out-format=xterm256", "highlight"],
        ["pygmentize -f terminal256 -O style=monokai", "Pygments"],
        ["bat --color=always --style=plain --paging=never", "bat"],
        ["", "Off"],
      ),
    },
    {
      path: "codeLineNumbers",
      label: "Show line numbers",
      kind: "boolean",
      local: true,
      factoryValue: () => "true",
      read: () => String(layers().shared.codeLineNumbers !== false),
    },
    ...themesFor.map(
      (tool): ConfigField => ({
        path: `codeTheme/${tool}`,
        label: "Syntax theme",
        local: true,
        factoryValue: () => "",
        hidden: tool !== engine(),
        options: () => [
          { value: "", label: tool === "bat" ? "Auto (ANSI)" : "Use command default" },
          ...(themes()?.themes ?? []).map((value) => ({ value, label: value })),
        ],
        read: () => String(layers().shared[`codeTheme/${tool}`] ?? ""),
      }),
    ),
  ];
  return (
    <>
      <DaemonForm
        id="code"
        fields={fields()}
        afterSave={(changes) => {
          for (const [key, value] of Object.entries(changes)) {
            if (key === "codeMirror") preferences.set("shared", key, value === "true");
            else if (key === "codeLineNumbers") {
              if (value === "true") preferences.reset("shared", key);
              else preferences.set("shared", key, false);
            } else if (key.startsWith("codeTheme/")) {
              if (value) preferences.set("shared", key, value);
              else preferences.reset("shared", key);
            }
          }
          if (Object.hasOwn(changes, "commands.highlighter")) void files.themes.refresh();
          // Running pagers keep the commands they started with.
          if (Object.keys(changes).some((key) => key !== "codeMirror")) offerReaderRestart(app);
        }}
      />
      <Preview>
        <Status error={error() || previewError()} />
        <p class="settings-scope">Pager · {pager() === "auto" ? autoLabel("pager") : pager() || "Off"}</p>
        <SourceText text={sample} highlighted={color()} numbers={values().codeLineNumbers !== "false"} />
      </Preview>
    </>
  );
}
