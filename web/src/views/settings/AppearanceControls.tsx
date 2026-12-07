//! Shared theme file import, font discovery and settings preview layout.

import type { JSX } from "@solidjs/web";
import { createEffect, createSignal, onCleanup, Show } from "solid-js";
import { useApp } from "../../app/context";
import { object } from "../../app/services/preferences";
import { DEFAULT_TERMINAL_FONT, type InstalledFont, installedFonts } from "../../platform/fonts";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import { appearance, parseTheme, slotKey } from "../../ui/themes/themes";
import { controls, Group, SettingRow } from "./controls";

import { fontGroups } from "./fontGroups";

export function Preview(props: { children: JSX.Element }) {
  return (
    <section class="settings-group settings-preview">
      <h3>Preview</h3>
      {props.children}
    </section>
  );
}

export function ThemeImport(props: { kind: "ui" | "terminal" }) {
  const { hub } = useApp();
  const c = controls();
  const [error, setError] = createSignal("");
  const [message, setMessage] = createSignal("");
  let revision = 0;
  onCleanup(() => {
    revision++;
  });
  return (
    <>
      <SettingRow label="Import theme" hint="Choose a version-one SlopWorld TOML theme.">
        <input
          class="input"
          aria-label="Import theme"
          type="file"
          accept=".toml"
          onChange={async (event) => {
            const file = event.currentTarget.files?.[0];
            event.currentTarget.value = "";
            if (!file) return;
            const request = ++revision;
            const generation = hub.generation;
            const current = () => request === revision && generation === hub.generation;
            setError("");
            setMessage("");
            try {
              if (file.size > 16_384) throw new Error("Choose a theme smaller than 16 KB.");
              const text = await file.text();
              if (!current()) return;
              const palette = parseTheme(text);
              if (!palette[props.kind]) throw new Error(`Choose a ${props.kind === "ui" ? "UI" : "terminal"} theme.`);
              const key = props.kind === "ui" ? "uiThemes" : "terminalThemes";
              c.set("shared", key, { ...object(c.read("shared", key)), [palette.id]: text });
              // A UI theme fills the slot in use, so the import shows at once.
              c.set("shared", props.kind === "ui" ? slotKey(appearance.get()) : "terminalTheme", palette.id);
              setMessage(`Applied ${palette.label}.`);
            } catch (failure) {
              if (current()) setError(describeError(failure));
            }
          }}
        />
      </SettingRow>
      <Status error={error()}>{message()}</Status>
    </>
  );
}

export function FontPicker(props: { kind: "ui" | "terminal" }) {
  const { hub } = useApp();
  const c = controls();
  const status = useValue(hub.status);
  const [catalog, setCatalog] = createSignal<readonly InstalledFont[]>([]);
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const key = props.kind === "ui" ? "uiFont" : "terminalFont";
  const value = () => String(c.read("device", key) ?? "");
  let revision = 0;
  onCleanup(() => {
    revision++;
  });
  const available = () => hub.transport.kind === "tauri" || status().kind === "connected";
  const rescan = async () => {
    const request = ++revision;
    const generation = hub.generation;
    const current = () => request === revision && (hub.transport.kind === "tauri" || hub.generation === generation);
    setBusy(true);
    setError("");
    try {
      const fonts = await installedFonts(hub);
      if (current()) setCatalog(fonts);
    } catch (failure) {
      if (current()) setError(describeError(failure));
    } finally {
      if (current()) setBusy(false);
    }
  };
  createEffect(available, (ready) => {
    if (ready) void rescan();
    else {
      revision++;
      setBusy(false);
      setCatalog([]);
    }
  });
  const choices = () => {
    const fonts = catalog()
      .filter((font) => props.kind === "ui" || font.monospace)
      .map(({ family }) => family);
    const saved = value();
    if (saved && !fonts.some((font) => font === saved)) fonts.push(saved);
    return [
      { value: "", label: "Auto" },
      ...fontGroups(fonts).map(({ label, faces }) =>
        faces.length === 1
          ? { value: faces[0]!, label: faces[0]! }
          : { label, children: () => faces.map((name) => ({ value: name, label: name })) },
      ),
    ];
  };
  return (
    <Group title="Font" scope="device">
      {c.select("device", key, props.kind === "ui" ? "UI font" : "Terminal font", choices, "")}
      {props.kind === "ui"
        ? c.number("device", "uiFontSize", "Font size", 14, 0, 24, 1, "0 uses the default sizes.")
        : c.number("device", "terminalSize", "Font size", DEFAULT_TERMINAL_FONT.size, 8, 40)}
      <Show when={props.kind === "terminal"}>
        {c.check(
          "device",
          "terminalLigatures",
          "Ligatures",
          true,
          "WebKit (Safari, the desktop app) cannot turn them off: there, off draws ASCII glyph by glyph, which is slower.",
        )}
      </Show>
      <Button disabled={!available() || busy()} onClick={() => void rescan()}>
        Rescan installed fonts
      </Button>
      <Status busy={busy()} error={error()} />
      <Show when={!available()}>
        <Status>Waiting for the daemon</Status>
      </Show>
    </Group>
  );
}
