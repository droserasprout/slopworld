//! Shared theme file import, font discovery and settings preview layout.

import type { JSX } from "@solidjs/web";
import { createEffect, createSignal, onCleanup, Show, untrack } from "solid-js";
import { useApp } from "../../app/context";
import { object } from "../../app/services/preferences";
import {
  autoFont,
  browserFonts,
  browserFontsGranted,
  canListBrowserFonts,
  desktopFonts,
  type FontKind,
  type FontSource,
  fontChoice,
  fontValue,
  hostFonts,
  liveFontSources,
  PREFERRED,
} from "../../platform/fontSources";
import { DEFAULT_TERMINAL_FONT, type InstalledFont } from "../../platform/fonts";
import { describeError } from "../../protocol/wire";
import { Button, Status } from "../../ui/kit/Fields";
import type { SelectorOption } from "../../ui/kit/Selector";
import { useValue } from "../../ui/reactive";
import { appearance, DEFAULT_UI_FONT_SIZE, parseTheme, slotKey } from "../../ui/themes/themes";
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
              // A UI theme fills its own slot, an untagged one the slot in use.
              const slot = palette.appearance ?? appearance.get();
              c.set("shared", props.kind === "ui" ? slotKey(slot) : "terminalTheme", palette.id);
              setMessage(
                props.kind === "ui" && slot !== appearance.get()
                  ? `Set ${palette.label} as the ${slot} theme.`
                  : `Applied ${palette.label}.`,
              );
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

const ON_DEVICE = "This device";
const ON_HOST = "Host";

export function FontPicker(props: { kind: FontKind }) {
  const { hub } = useApp();
  const c = controls();
  const status = useValue(hub.status);
  const sources = liveFontSources(hub);
  const platform = hub.transport.kind;
  const desktop = platform === "tauri";
  // Null until listed: a browser lists this device's fonts only with permission.
  const [device, setDevice] = createSignal<readonly InstalledFont[] | null>(null);
  const [host, setHost] = createSignal<readonly InstalledFont[]>([]);
  const [local, setLocal] = createSignal(false);
  // What Auto picks here, for its label; the system's own default when no preferred font is found.
  const [auto, setAuto] = createSignal("");
  const [error, setError] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const key = props.kind === "ui" ? "uiFont" : "terminalFont";
  const raw = () => String(c.read("device", key) ?? "");
  const saved = () => fontChoice(raw(), platform);
  // A bare name from before the two lists means what it meant then; store it tagged.
  createEffect(raw, (value) => {
    const choice = fontChoice(value, platform);
    if (choice.source !== "auto" && value !== fontValue(choice.source, choice.family)) {
      c.set("device", key, fontValue(choice.source, choice.family));
    }
  });
  let revision = 0;
  onCleanup(() => {
    revision++;
  });
  const connected = () => status().kind === "connected";
  const rescan = async (ask = false) => {
    const request = ++revision;
    const current = () => request === revision;
    setBusy(true);
    setError("");
    try {
      const listDevice = async () =>
        desktop ? desktopFonts(true) : ask || (await browserFontsGranted()) ? browserFonts() : device();
      const settled = async () => {
        const choice = await autoFont(props.kind, sources);
        if (choice.family) return choice.family;
        return (await sources.deviceFallbacks("", props.kind))[0] ?? "system default";
      };
      const [mine, theirs, same, picked] = await Promise.all([
        listDevice(),
        connected() ? hostFonts(hub) : Promise.resolve([]),
        sources.sameMachine(),
        settled(),
      ]);
      if (!current()) return;
      setDevice(mine);
      setHost(theirs);
      setLocal(same);
      setAuto(picked);
    } catch (failure) {
      if (current()) setError(describeError(failure));
    } finally {
      if (current()) setBusy(false);
    }
  };
  // The scan is an action: it reads what it needs once, whenever the connection changes.
  createEffect(connected, () => untrack(() => void rescan()));
  const fit = (fonts: readonly InstalledFont[]) =>
    fonts.filter((font) => props.kind === "ui" || font.monospace).map(({ family }) => family);
  const entries = (source: FontSource, names: readonly string[]): SelectorOption<string>[] => {
    const choice = saved();
    const all = choice.source === source && !names.includes(choice.family) ? [...names, choice.family] : names;
    return fontGroups(all).map(({ label, faces }) =>
      faces.length === 1
        ? { value: fontValue(source, faces[0]!), label: faces[0]! }
        : { label, children: () => faces.map((name) => ({ value: fontValue(source, name), label: name })) },
    );
  };
  const deviceEntries = (): SelectorOption<string>[] => {
    const listed = device();
    const named: SelectorOption<string>[] = desktop
      ? []
      : [
          ...(listed === null && canListBrowserFonts()
            ? [{ label: "Show this device's fonts", run: () => void rescan(true) }]
            : []),
          {
            label: "Font name",
            input: {
              placeholder: "Font name on this device",
              validate: (text: string) => (text.trim() ? null : "Type a font family name."),
              choose: (text: string) => fontValue("device", text.trim()),
            },
          },
        ];
    return [...named, ...entries("device", fit(listed ?? []))];
  };
  const choices = (): SelectorOption<string>[] => {
    const automatic = { value: "", label: auto() ? `Auto (${auto()})` : "Auto" };
    if (local()) return [automatic, ...entries("device", fit(device() ?? []))];
    return [
      automatic,
      { label: ON_DEVICE, children: deviceEntries },
      {
        label: ON_HOST,
        children: () =>
          connected() ? entries("host", fit(host())) : [{ label: "Waiting for the daemon", disabled: true, value: "" }],
      },
    ];
  };
  return (
    <Group title="Font" scope="device">
      {c.select(
        "device",
        key,
        props.kind === "ui" ? "UI font" : "Terminal font",
        choices,
        "",
        () => `Auto uses the first of ${PREFERRED[props.kind].join(", ")} on this device, else on the host.`,
      )}
      {props.kind === "ui"
        ? c.number("device", "uiFontSize", "Font size", DEFAULT_UI_FONT_SIZE, 0, 24, 1, "0 uses the default size.")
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
      <Button disabled={busy()} onClick={() => void rescan()}>
        Rescan installed fonts
      </Button>
      <Status busy={busy()} error={error()} />
    </Group>
  );
}
