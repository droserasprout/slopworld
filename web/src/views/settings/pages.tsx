//! The settings page tree, in display order.
//!
//! Individual pages live in `pages/`. A category opens its first child.

import type { JSX } from "@solidjs/web";
import type { Value } from "../../hub/value";
import { AboutSettings } from "./pages/about";
import { AppPresetsSettings } from "./pages/apps";
import { AudioSettings } from "./pages/audio";
import { BinariesSettings } from "./pages/binaries";
import { Reader } from "./pages/code";
import { CommandDefaultsSettings } from "./pages/defaults";
import { DisplaySettings } from "./pages/display";
import { GeneralSettings } from "./pages/general";
import { InstructionsSettings } from "./pages/instructions";
import { Appearance } from "./pages/interface";
import { Keybindings } from "./pages/keyboard";
import { NotificationsSettings } from "./pages/notifications";
import { ProfilesSection } from "./pages/profiles";
import { SandboxSettings } from "./pages/sandbox";
import { SandboxAccessSettings } from "./pages/sandboxAccess";
import { StorageSettings } from "./pages/storage";
import { Terminal } from "./pages/terminal";
import { UsageSettings } from "./pages/usage";
import { WorkersSettings } from "./pages/workers";
import { Sidebar } from "./pages/workspace";
import type { SearchEntry } from "./search";

export type PageId =
  | "general"
  | "display"
  | "appearance"
  | "interface"
  | "workspace"
  | "terminal"
  | "code"
  | "integrations"
  | "usage"
  | "agents"
  | "instructions"
  | "workers"
  | "notifications"
  | "access"
  | "sandbox"
  | "storage"
  | "commands"
  | "defaults"
  | "apps"
  | "binaries"
  | "keyboard"
  | "audio"
  | "about";

export interface SettingsPage {
  readonly id: PageId;
  readonly label: string;
  readonly parent?: PageId;
  /** A group without a component opens its first child. */
  readonly component?: (newPreset: Value<boolean>, storageAgent: Value<string>) => JSX.Element;
  /** The group titles and setting labels the page shows, for search. */
  readonly search?: readonly SearchEntry[];
}

// What each page shows, for search: group titles and setting labels exactly as rendered.
const generalSearch: readonly SearchEntry[] = [
  { label: "Connection", keywords: ["daemon", "version", "hostname", "slopd"] },
  { label: "Locale", keywords: ["language", "region"] },
  {
    label: "Time zone",
    group: "Locale",
    keywords: ["tz", "timezone", "clock"],
  },
  {
    label: "Time format",
    group: "Locale",
    keywords: ["12-hour", "24-hour", "clock"],
  },
  { label: "Date format", group: "Locale" },
  { label: "Files and Git" },
  {
    label: "Watch for changes",
    group: "Files and Git",
    keywords: ["poll", "refresh", "reload"],
  },
  { label: "Avatar", keywords: ["host", "icon", "picture"] },
  { label: "Configuration", keywords: ["config.toml", "toml", "raw"] },
  {
    label: "Paired devices",
    keywords: ["pairing", "browsers", "phone", "token"],
  },
];

const displaySearch: readonly SearchEntry[] = [
  { label: "Window" },
  { label: "Fullscreen", group: "Window", keywords: ["kiosk"] },
  {
    label: "Inhibit screensaver",
    group: "Window",
    keywords: ["idle", "sleep", "lock", "screen saver"],
  },
];

const interfaceSearch: readonly SearchEntry[] = [
  { label: "Color", keywords: ["theme", "palette"] },
  {
    label: "Color mode",
    group: "Color",
    keywords: ["dark", "light", "system", "theme"],
  },
  { label: "Dark theme", group: "Color", keywords: ["palette"] },
  { label: "Light theme", group: "Color", keywords: ["palette"] },
  { label: "Import theme", group: "Color", keywords: ["base16", "custom"] },
  { label: "Font", keywords: ["typeface"] },
  { label: "UI font", group: "Font", keywords: ["typeface", "family"] },
  { label: "Font size", group: "Font", keywords: ["text size"] },
  { label: "Display" },
  { label: "UI scale", group: "Display", keywords: ["zoom", "size", "hidpi"] },
  { label: "Preview" },
];

const workspaceSearch: readonly SearchEntry[] = [
  { label: "Workspace chrome", keywords: ["layout"] },
  { label: "Show sidebar", group: "Workspace chrome", keywords: ["hide"] },
  {
    label: "Sidebar position",
    group: "Workspace chrome",
    keywords: ["left", "right"],
  },
  { label: "Show agent status indicators", group: "Workspace chrome" },
  {
    label: "Visible agent states",
    group: "Workspace chrome",
    keywords: ["filter", "status"],
  },
  {
    label: "Show provider usage in the top bar",
    group: "Workspace chrome",
    keywords: ["limits", "quota", "topbar"],
  },
  {
    label: "Show jukebox in the top bar",
    group: "Workspace chrome",
    keywords: ["music", "radio"],
  },
  {
    label: "Show board button",
    group: "Workspace chrome",
    keywords: ["kanban", "cards"],
  },
  {
    label: "Show usage spent instead of remaining",
    group: "Workspace chrome",
    keywords: ["limits", "quota"],
  },
  {
    label: "Density",
    group: "Workspace chrome",
    keywords: ["compact", "spacing"],
  },
];

const terminalSearch: readonly SearchEntry[] = [
  { label: "Palette and cursor", keywords: ["colors", "theme"] },
  {
    label: "Terminal theme",
    group: "Palette and cursor",
    keywords: ["colors", "palette"],
  },
  {
    label: "Cursor shape",
    group: "Palette and cursor",
    keywords: ["block", "bar", "underline"],
  },
  { label: "Cursor color", group: "Palette and cursor" },
  {
    label: "Import theme",
    group: "Palette and cursor",
    keywords: ["base16", "custom"],
  },
  { label: "Font", keywords: ["typeface"] },
  {
    label: "Terminal font",
    group: "Font",
    keywords: ["typeface", "monospace"],
  },
  { label: "Font size", group: "Font", keywords: ["text size"] },
  { label: "Ligatures", group: "Font" },
  { label: "Preview" },
];

const codeSearch: readonly SearchEntry[] = [
  { label: "Text" },
  { label: "Show line numbers", group: "Text", keywords: ["gutter", "editor", "codemirror"] },
  { label: "Preview" },
];

const usageSearch: readonly SearchEntry[] = [
  {
    label: "Global polling interval (seconds)",
    keywords: ["refresh", "limits", "quota", "provider"],
  },
];

const instructionsSearch: readonly SearchEntry[] = [
  { label: "Worktrees: include in the briefing", keywords: ["rules", "prompt", "prime"] },
  { label: "Worktrees: text", keywords: ["rules", "prompt", "checkout"] },
  { label: "Delegation: include in the briefing", keywords: ["rules", "prompt", "prime"] },
  { label: "Delegation: text", keywords: ["rules", "prompt", "workers", "subagents"] },
  { label: "Board: include in the briefing", keywords: ["rules", "prompt", "prime"] },
  { label: "Board: text", keywords: ["rules", "prompt", "cards"] },
  { label: "Finishing: include in the briefing", keywords: ["rules", "prompt", "prime"] },
  { label: "Finishing: text", keywords: ["rules", "prompt", "checks", "review", "land"] },
  { label: "Asking the user: include in the briefing", keywords: ["rules", "prompt", "prime"] },
  { label: "Asking the user: text", keywords: ["rules", "prompt", "decision", "question"] },
];

const workersSearch: readonly SearchEntry[] = [
  {
    label: "Most running workers (0: no limit)",
    keywords: ["limit", "cap", "queue", "concurrency", "max"],
  },
];

const notificationsSearch: readonly SearchEntry[] = [
  {
    label: "Agent finished a turn: in the workspace",
    keywords: ["alert", "notify"],
  },
  {
    label: "Agent finished a turn: system notification",
    keywords: ["alert", "notify"],
  },
  {
    label: "Agent needs input (terminal bell): in the workspace",
    keywords: ["alert", "notify"],
  },
  {
    label: "Agent needs input (terminal bell): system notification",
    keywords: ["alert", "notify"],
  },
  {
    label: "Agent exited unexpectedly: in the workspace",
    keywords: ["alert", "notify"],
  },
  {
    label: "Agent exited unexpectedly: system notification",
    keywords: ["alert", "notify"],
  },
  {
    label: "Task you sent finished: in the workspace",
    keywords: ["alert", "notify"],
  },
  {
    label: "Task you sent finished: system notification",
    keywords: ["alert", "notify"],
  },
  {
    label: "Task you sent failed: in the workspace",
    keywords: ["alert", "notify"],
  },
  {
    label: "Task you sent failed: system notification",
    keywords: ["alert", "notify"],
  },
  {
    label: "Decision waiting in the Inbox: in the workspace",
    keywords: ["alert", "notify", "question"],
  },
  {
    label: "Decision waiting in the Inbox: system notification",
    keywords: ["alert", "notify", "question"],
  },
  {
    label: "Notice from a flow: in the workspace",
    keywords: ["alert", "notify"],
  },
  {
    label: "Notice from a flow: system notification",
    keywords: ["alert", "notify"],
  },
  {
    label: "Flow run failed: in the workspace",
    keywords: ["alert", "notify", "error"],
  },
  {
    label: "Flow run failed: system notification",
    keywords: ["alert", "notify", "error"],
  },
  {
    label: "Minimum turn length before notifying (seconds)",
    keywords: ["threshold", "delay"],
  },
  { label: "This device" },
  {
    label: "Show alerts inside the workspace",
    group: "This device",
    keywords: ["toast"],
  },
  {
    label: "System notifications",
    group: "This device",
    keywords: ["desktop", "permission", "os"],
  },
];

const accessSearch: readonly SearchEntry[] = [
  { label: "Host access", keywords: ["permissions"] },
  { label: "SSH", group: "Host access", keywords: ["ssh-agent", "keys"] },
  { label: "Containers", group: "Host access", keywords: ["docker", "podman"] },
  {
    label: "Desktop services",
    group: "Host access",
    keywords: ["dbus", "d-bus"],
  },
  { label: "X11 display", group: "Host access", keywords: ["xorg"] },
  {
    label: "SlopWorld control",
    group: "Host access",
    keywords: ["slopctl", "socket"],
  },
  { label: "Your accounts", keywords: ["credentials"] },
  {
    label: "GPG",
    group: "Your accounts",
    keywords: ["pgp", "signing", "keys"],
  },
  {
    label: "GitHub and GitLab",
    group: "Your accounts",
    keywords: ["gh", "glab", "git", "tokens"],
  },
  {
    label: "Cloud",
    group: "Your accounts",
    keywords: ["aws", "gcloud", "azure", "kubernetes"],
  },
  {
    label: "Secrets and tokens",
    group: "Your accounts",
    keywords: ["passwords", "keyring", "credentials"],
  },
  {
    label: "Browser profiles",
    group: "Your accounts",
    keywords: ["chrome", "firefox", "cookies"],
  },
  { label: "This computer" },
  { label: "Wayland display", group: "This computer" },
  {
    label: "Audio",
    group: "This computer",
    keywords: ["pipewire", "pulseaudio", "sound"],
  },
  { label: "Devices", group: "This computer", keywords: ["usb", "dev", "gpu"] },
  {
    label: "Startup files",
    group: "This computer",
    keywords: ["autostart", "bashrc", "profile", "dotfiles"],
  },
  { label: "Always protected" },
];

const sandboxSearch: readonly SearchEntry[] = [
  { label: "System presets", keywords: ["sandbox", "bubblewrap"] },
  { label: "User presets", keywords: ["sandbox", "custom"] },
];

const storageSearch: readonly SearchEntry[] = [
  {
    label: "App profiles",
    keywords: ["claude code", "codex", "config home", "CLAUDE_CONFIG_DIR"],
  },
];

const defaultsSearch: readonly SearchEntry[] = [
  { label: "Agent", keywords: ["default app", "claude", "codex", "command"] },
  { label: "Agent shell", keywords: ["default shell", "command"] },
  {
    label: "User shell",
    keywords: ["default shell", "bash", "zsh", "fish", "command"],
  },
];

const appsSearch: readonly SearchEntry[] = [
  { label: "System presets", keywords: ["apps", "claude", "codex", "launch"] },
  { label: "User presets", keywords: ["apps", "custom", "launch"] },
];

const binariesSearch: readonly SearchEntry[] = [
  { label: "SlopWorld", keywords: ["slopctl", "path"] },
  { label: "Runtime", keywords: ["path", "node", "git"] },
  { label: "Agent CLIs", keywords: ["path", "claude", "codex"] },
  {
    label: "Desktop, audio, and clipboard",
    keywords: ["path", "wl-copy", "xclip", "mpv"],
  },
];

const keyboardSearch: readonly SearchEntry[] = [
  {
    label: "Commands",
    keywords: ["shortcuts", "keybindings", "hotkeys", "keys", "chords"],
  },
];

const audioSearch: readonly SearchEntry[] = [
  { label: "Playback", keywords: ["sound", "music"] },
  { label: "Volume", group: "Playback", keywords: ["loudness"] },
  { label: "Mute", group: "Playback", keywords: ["silence"] },
  {
    label: "Playback location",
    group: "Playback",
    keywords: ["output", "device", "host", "browser"],
  },
  { label: "Tune", group: "Playback", keywords: ["station", "radio"] },
  { label: "Sources", keywords: ["stations", "radio", "streams"] },
  { label: "Radio output", keywords: ["speaker", "sink"] },
];

const aboutSearch: readonly SearchEntry[] = [
  { label: "SlopWorld", keywords: ["version", "license"] },
  {
    label: "Third-party components",
    keywords: ["licenses", "credits", "attributions"],
  },
];

export const settingsPages: readonly SettingsPage[] = [
  {
    id: "general",
    search: generalSearch,
    label: "General",
    component: GeneralSettings,
  },
  {
    id: "display",
    search: displaySearch,
    label: "Display",
    component: DisplaySettings,
  },
  { id: "appearance", label: "Appearance" },
  {
    id: "interface",
    search: interfaceSearch,
    label: "Interface",
    parent: "appearance",
    component: Appearance,
  },
  {
    id: "workspace",
    search: workspaceSearch,
    label: "Workspace",
    parent: "appearance",
    component: Sidebar,
  },
  {
    id: "terminal",
    search: terminalSearch,
    label: "Terminal",
    parent: "appearance",
    component: Terminal,
  },
  {
    id: "code",
    search: codeSearch,
    label: "Code",
    parent: "appearance",
    component: Reader,
  },
  { id: "integrations", label: "Integrations" },
  {
    id: "usage",
    search: usageSearch,
    label: "Usage",
    parent: "integrations",
    component: UsageSettings,
  },
  { id: "agents", label: "Agents" },
  {
    id: "instructions",
    search: instructionsSearch,
    label: "Instructions",
    parent: "agents",
    component: InstructionsSettings,
  },
  {
    id: "workers",
    search: workersSearch,
    label: "Workers",
    parent: "agents",
    component: WorkersSettings,
  },
  {
    id: "notifications",
    search: notificationsSearch,
    label: "Notifications",
    parent: "agents",
    component: NotificationsSettings,
  },
  {
    id: "access",
    search: accessSearch,
    label: "Sandbox",
    component: SandboxAccessSettings,
  },
  {
    id: "sandbox",
    search: sandboxSearch,
    label: "Presets",
    parent: "access",
    component: SandboxSettings,
  },
  {
    id: "storage",
    search: storageSearch,
    label: "Storage",
    component: (_, agent) => (
      <>
        <ProfilesSection />
        <StorageSettings agent={agent} />
      </>
    ),
  },
  { id: "commands", label: "Commands" },
  {
    id: "defaults",
    search: defaultsSearch,
    label: "Defaults",
    parent: "commands",
    component: CommandDefaultsSettings,
  },
  {
    id: "apps",
    search: appsSearch,
    label: "Apps",
    parent: "commands",
    component: AppPresetsSettings,
  },
  {
    id: "binaries",
    search: binariesSearch,
    label: "Binaries",
    parent: "commands",
    component: BinariesSettings,
  },
  {
    id: "keyboard",
    search: keyboardSearch,
    label: "Keyboard",
    component: Keybindings,
  },
  {
    id: "audio",
    search: audioSearch,
    label: "Audio",
    component: AudioSettings,
  },
  {
    id: "about",
    search: aboutSearch,
    label: "About",
    component: AboutSettings,
  },
];

/** The page a row shows: its own component, else its first child's. */
export function resolvePage(id: PageId): SettingsPage {
  const page = settingsPages.find((entry) => entry.id === id) ?? settingsPages[0]!;
  if (page.component) return page;
  return settingsPages.find((entry) => entry.parent === page.id && entry.component) ?? page;
}
