//! Settings pane and its client preference pages.

import { createSignal, For, onSettled, Show, type Accessor } from "solid-js";
import type { JSX } from "@solidjs/web";
import type { AppContext } from "../../app/context";
import { useApp } from "../../app/context";
import { object, type Scope } from "../../app/services/preferences";
import { terminalFontPreference } from "../../platform/fonts";
import { describeError } from "../../protocol/wire";
import { Button, Checkbox, Field, Select, Status } from "../../ui/kit/Fields";
import { useValue } from "../../ui/reactive";
import { bounded, palettes, parseTheme } from "../../ui/themes/themes";
import { normalizeChord } from "../../workspace/commands";
import type { ViewDefinition } from "../registry";
import { ConfigPage, configPages, type ConfigPageId } from "./ConfigPage";
import "./settings.css";

export const settingsView: ViewDefinition = {
  id: "settings",
  icon: "⚙",
  title: () => "Settings",
  component: SettingsView,
};

export function openSettings(app: AppContext): void {
  app.workspace.open("settings", {}, { reuseBy: [] });
}

const pages = {
  appearance: "Appearance", terminal: "Terminal", keybindings: "Keybindings",
  sidebar: "Sidebar and status bar", notifications: "Notifications", reader: "Code reader",
  ...configPages,
} as const;
type Page = keyof typeof pages;

function controls() {
  const { services: { preferences } } = useApp();
  const layers = useValue(preferences.layers);
  const read = (scope: Scope, key: string) => layers()[scope][key];
  const set = (scope: Scope, key: string, value: unknown) => preferences.set(scope, key, value);
  return {
    read, set,
    check: (scope: Scope, key: string, label: string, fallback = false) =>
      <Checkbox label={label} checked={() => typeof read(scope, key) === "boolean" ? read(scope, key) === true : fallback}
        onChange={(value) => set(scope, key, value)} />,
    select: (scope: Scope, key: string, label: string, options: Accessor<readonly { value: string; label: string }[]>, fallback: string) =>
      <Field label={label}>
        <Select options={options()} value={() => {
          const value = read(scope, key);
          return typeof value === "string" && options().some((entry) => entry.value === value) ? value : fallback;
        }} onChange={(value) => set(scope, key, value)} />
      </Field>,
    text: (scope: Scope, key: string, label: string, hint?: string) =>
      <Field label={label} hint={hint}>
        <input class="input" value={String(read(scope, key) ?? "")} onChange={(event) => set(scope, key, event.currentTarget.value.trim())} />
      </Field>,
    number: (scope: Scope, key: string, label: string, fallback: number, min: number, max: number, step = 1, hint?: string) =>
      <Field label={label} hint={hint}>
        <input class="input" type="number" min={min} max={max} step={step}
          value={bounded(read(scope, key), min, max, fallback)}
          onChange={(event) => {
            const value = bounded(event.currentTarget.valueAsNumber, min, max, fallback);
            event.currentTarget.value = String(value);
            set(scope, key, value);
          }} />
      </Field>,
  };
}

function options(...values: [string, string][]) {
  return () => values.map(([value, label]) => ({ value, label }));
}

function Group(props: { title: string; scope: Scope | "daemon"; children: JSX.Element }) {
  return <section class="settings-group">
    <h3>{props.title}</h3>
    <p class="settings-scope">{props.scope === "shared" ? "Shared across devices" : props.scope === "device" ? "This device" : "Daemon"}</p>
    {props.children}
  </section>;
}

function Appearance() {
  const c = controls();
  const layers = useValue(useApp().services.preferences.layers);
  return <>
    <Group title="Color" scope="shared">
      {c.select("shared", "uiTheme", "UI theme", () => [
        { value: "default", label: "SlopWorld" },
        ...palettes(layers().shared, "ui").map(({ id, label }) => ({ value: id, label })),
      ], "default")}
      {c.select("shared", "colorMode", "Color mode", options(["dark", "Dark"], ["light", "Light"], ["system", "System"]), "dark")}
      <p class="settings-scope">Color mode sets the light or dark variant of the default SlopWorld palette.</p>
      <ThemeImport />
    </Group>
    <Group title="Display" scope="device">
      {c.number("device", "uiScale", "UI scale", 1, 0.75, 1.75, 0.05)}
      {c.text("device", "uiFont", "UI font family", "Leave blank for the default font.")}
      {c.select("device", "uiDensity", "Density", options(["default", "Default"], ["compact", "Compact"]), "default")}
    </Group>
  </>;
}

function ThemeImport() {
  const c = controls();
  const [error, setError] = createSignal("");
  const [message, setMessage] = createSignal("");
  return <>
    <Field label="Import theme" hint="Choose a version-one SlopWorld UI or terminal TOML theme.">
      <input class="input" type="file" accept=".toml" onChange={async (event) => {
        const file = event.currentTarget.files?.[0];
        const input = event.currentTarget;
        if (!file) return;
        setError("");
        setMessage("");
        try {
          if (file.size > 16_384) throw new Error("Choose a theme smaller than 16 KB.");
          const text = await file.text();
          const palette = parseTheme(text);
          const key = palette.ui ? "uiThemes" : "terminalThemes";
          c.set("shared", key, { ...object(c.read("shared", key)), [palette.id]: text });
          c.set("shared", palette.ui ? "uiTheme" : "terminalTheme", palette.id);
          setMessage(`Applied ${palette.label}.`);
        } catch (failure) {
          setError(describeError(failure));
        } finally {
          input.value = "";
        }
      }} />
    </Field>
    <Status error={error()}>{message()}</Status>
  </>;
}

function Terminal() {
  const c = controls();
  const layers = useValue(useApp().services.preferences.layers);
  const font = useValue(terminalFontPreference);
  return <>
    <Group title="Palette and cursor" scope="shared">
      {c.select("shared", "terminalTheme", "Terminal theme", () => [
        { value: "match-ui", label: "Match UI" }, { value: "default", label: "SlopWorld" },
        ...palettes(layers().shared, "terminal").map(({ id, label }) => ({ value: id, label })),
      ], "match-ui")}
      {c.select("shared", "terminalCursor", "Cursor shape", options(["application", "Follow application"], ["block", "Block"], ["beam", "Beam"], ["underline", "Underline"]), "application")}
      {c.text("shared", "terminalCursorColor", "Cursor color", "Use a hex color, or leave blank to use the theme.")}
    </Group>
    <Group title="Font" scope="device">
      {c.text("device", "terminalFont", "Terminal font family", "Leave blank for the default monospace font.")}
      {c.number("device", "terminalSize", "Font size", font().size, 8, 40)}
      {c.number("device", "terminalLineHeight", "Line height", 1.1, 1, 2, 0.05)}
    </Group>
    <Group title="Behavior" scope="shared">
      {c.check("shared", "copyOnSelect", "Copy on select")}
      {c.check("shared", "confirmPaste", "Confirm multiline or image paste")}
      {c.number("shared", "scrollback", "Scrollback limit", 0, 0, 100_000, 1, "0 uses the daemon’s limit.")}
      {c.check("shared", "terminalBell", "Show terminal bell notifications", true)}
    </Group>
  </>;
}

function Keybindings() {
  const { commands } = useApp();
  const c = controls();
  const [list, setList] = createSignal(commands.list());
  const [warning, setWarning] = createSignal("");
  onSettled(() => commands.subscribe(() => setList(commands.list())));
  const change = (id: string, key: string | null) => {
    const overrides = { ...object(c.read("shared", "keybindings")) };
    const keys = key?.split("\n").map(normalizeChord).filter(Boolean) ?? [];
    const conflict = keys.find((chord) => commands.list().some((other) => other.id !== id && commands.keysFor(other.id).includes(chord)));
    if (conflict) {
      setWarning(`${conflict} is already assigned.`);
      return false;
    }
    setWarning("");
    if (key === null) delete overrides[id];
    else overrides[id] = keys;
    c.set("shared", "keybindings", overrides);
    return true;
  };
  return <Group title="Commands" scope="shared">
    <div class="settings-actions">
      <span>Enter one shortcut per line. Clear the field to unbind a command.</span>
      <Button onClick={() => { c.set("shared", "keybindings", {}); setWarning(""); }}>Reset all</Button>
    </div>
    <Status error={warning()} />
    <For each={list()} keyed={(command) => command.id}>{(command) =>
      <div class="settings-key">
        <Field label={command().title}>
          <textarea class="input mono" rows={2} value={commands.keysFor(command().id).join("\n")} data-keybinding
            onChange={(event) => {
              const id = command().id;
              if (!change(id, event.currentTarget.value)) event.currentTarget.value = commands.keysFor(id).join("\n");
            }} />
        </Field>
        <Button onClick={() => change(command().id, null)} disabled={!Object.hasOwn(object(c.read("shared", "keybindings")), command().id)}>Reset</Button>
      </div>
    }</For>
  </Group>;
}

function Sidebar() {
  const c = controls();
  const { workspace } = useApp();
  const visible = useValue(workspace.sidebarVisible);
  return <Group title="Workspace chrome" scope="device">
    <Checkbox label="Show sidebar" checked={visible} onChange={(value) => {
      if (visible() !== value) workspace.toggleSidebar();
    }} />
    {c.select("device", "sidebarSide", "Sidebar position", options(["left", "Left"], ["right", "Right"]), "left")}
    {c.number("device", "sidebarWidth", "Sidebar width", 270, 180, 520, 5)}
    {c.check("device", "sidebarHiddenFiles", "Show hidden files")}
    {c.check("device", "sidebarIgnoredFiles", "Show ignored files")}
    {c.check("device", "agentIndicators", "Show agent startup and network indicators", true)}
    <AgentFilter />
    {c.check("device", "statusbarUsage", "Show provider usage", true)}
    {c.check("device", "statusbarJukebox", "Show jukebox", true)}
    {c.check("device", "statusbarBoard", "Show board shortcut", false)}
    {c.check("device", "usageSpent", "Show usage spent instead of remaining", true)}
    {c.select("device", "statusbarClock", "Clock", options(["off", "Off"], ["24h", "24-hour"], ["12h", "12-hour"]), "off")}
    {c.text("device", "timeZone", "Clock time zone", "Use an IANA time zone, or leave blank for system time.")}
  </Group>;
}

function AgentFilter() {
  const c = controls();
  const states = [
    ["working", "Working"], ["idle", "Idle"], ["down", "Down"],
  ] as const;
  const visible = () => {
    const raw = c.read("device", "sidebarAgentStatus");
    if (!Array.isArray(raw)) return states.map(([id]) => id);
    return raw.map((value) => value === "active" ? "working" : value);
  };
  return <fieldset>
    <legend>Visible agent states</legend>
    <For each={states}>{([id, label]) => <Checkbox label={label} checked={() => visible().includes(id)}
      onChange={(value) => c.set("device", "sidebarAgentStatus", value ? [...visible(), id] : visible().filter((item) => item !== id))} />
    }</For>
  </fieldset>;
}

function Notifications() {
  const c = controls();
  return <Group title="Alerts" scope="device">
    {c.check("device", "showAlerts", "Show alerts inside the workspace", true)}
  </Group>;
}

function Reader() {
  const c = controls();
  const { services: { files } } = useApp();
  const themes = useValue(files.themes.value);
  onSettled(() => files.themes.retain());
  return <Group title="Source view" scope="shared">
    {c.check("shared", "codeLineNumbers", "Show line numbers", true)}
    {c.select("shared", `codeTheme/${themes()?.engine ?? ""}`, "Syntax theme", () => [
      { value: "", label: "Automatic" },
      ...(themes()?.themes ?? []).map((theme) => ({ value: theme, label: theme })),
    ], "")}
  </Group>;
}

const clientPages = {
  appearance: Appearance, terminal: Terminal, keybindings: Keybindings,
  sidebar: Sidebar, notifications: Notifications, reader: Reader,
};

function SettingsView() {
  const [page, setPage] = createSignal<Page>("appearance");
  const { services: { preferences } } = useApp();
  const canImport = useValue(preferences.canImport);
  const error = useValue(preferences.error);
  return <div class="settings-view">
    <nav class="settings-nav" aria-label="Settings pages">
      <For each={Object.entries(pages) as [Page, string][]}>{([id, title]) =>
        <button type="button" aria-current={page() === id ? "page" : undefined} onClick={() => setPage(id)}>{title}</button>
      }</For>
    </nav>
    <article class="settings-page">
      <h2>{pages[page()]}</h2>
      <Status error={error()} />
      <Show when={canImport()}><ProfileImport /></Show>
      <Show when={page()} keyed>{(id) => {
        if (id in clientPages) {
          const Content = clientPages[id as keyof typeof clientPages];
          return <Content />;
        }
        return <ConfigPage page={id as ConfigPageId} />;
      }}</Show>
    </article>
  </div>;
}

function ProfileImport() {
  const { services: { preferences } } = useApp();
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const run = async (file?: File) => {
    setBusy(true);
    setError("");
    try {
      if (file && file.size > 262_144) throw new Error("Choose a profile settings file smaller than 256 KB.");
      await preferences.importProfile(await file?.text());
    } catch (failure) {
      setError(describeError(failure));
    } finally {
      setBusy(false);
    }
  };
  return <section class="settings-import">
    <h3>Import RimWorld profile settings</h3>
    <div class="settings-actions">
      <Button disabled={busy()} onClick={() => void run()}>Import daemon profile</Button>
      <label>Upload settings file <input type="file" accept=".toml,.xml" disabled={busy()}
        onChange={(event) => {
          const file = event.currentTarget.files?.[0];
          if (file) void run(file);
        }} /></label>
    </div>
    <Status busy={busy()} error={error()} />
  </section>;
}
