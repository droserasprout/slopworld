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
import { CredentialsSettings } from "./pages/credentials";
import { CommandDefaultsSettings } from "./pages/defaults";
import { DisplaySettings } from "./pages/display";
import { GeneralSettings } from "./pages/general";
import { Appearance } from "./pages/interface";
import { Keybindings } from "./pages/keyboard";
import { ProfilesSection } from "./pages/profiles";
import { SandboxSettings } from "./pages/sandbox";
import { SandboxAccessSettings } from "./pages/sandboxAccess";
import { StorageSettings } from "./pages/storage";
import { Terminal } from "./pages/terminal";
import { UsageSettings } from "./pages/usage";
import { WorkersSettings } from "./pages/workers";
import { Notifications, Sidebar } from "./pages/workspace";

export type PageId =
  | "general"
  | "display"
  | "appearance"
  | "interface"
  | "workspace"
  | "terminal"
  | "code"
  | "integrations"
  | "credentials"
  | "usage"
  | "agents"
  | "workers"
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
}

export const settingsPages: readonly SettingsPage[] = [
  { id: "general", label: "General", component: GeneralSettings },
  { id: "display", label: "Display", component: DisplaySettings },
  { id: "appearance", label: "Appearance" },
  { id: "interface", label: "Interface", parent: "appearance", component: Appearance },
  {
    id: "workspace",
    label: "Workspace",
    parent: "appearance",
    component: () => (
      <>
        <Sidebar />
        <Notifications />
      </>
    ),
  },
  { id: "terminal", label: "Terminal", parent: "appearance", component: Terminal },
  { id: "code", label: "Code", parent: "appearance", component: Reader },
  { id: "integrations", label: "Integrations" },
  { id: "credentials", label: "Credentials", parent: "integrations", component: CredentialsSettings },
  { id: "usage", label: "Usage", parent: "integrations", component: UsageSettings },
  { id: "agents", label: "Agents" },
  { id: "workers", label: "Workers", parent: "agents", component: WorkersSettings },
  { id: "access", label: "Sandbox", component: SandboxAccessSettings },
  { id: "sandbox", label: "Presets", parent: "access", component: SandboxSettings },
  {
    id: "storage",
    label: "Storage",
    component: (_, agent) => (
      <>
        <ProfilesSection />
        <StorageSettings agent={agent} />
      </>
    ),
  },
  { id: "commands", label: "Commands" },
  { id: "defaults", label: "Defaults", parent: "commands", component: CommandDefaultsSettings },
  { id: "apps", label: "Apps", parent: "commands", component: AppPresetsSettings },
  { id: "binaries", label: "Binaries", parent: "commands", component: BinariesSettings },
  { id: "keyboard", label: "Keyboard", component: Keybindings },
  { id: "audio", label: "Audio", component: AudioSettings },
  { id: "about", label: "About", component: AboutSettings },
];

/** The page a row shows: its own component, else its first child's. */
export function resolvePage(id: PageId): SettingsPage {
  const page = settingsPages.find((entry) => entry.id === id) ?? settingsPages[0]!;
  if (page.component) return page;
  return settingsPages.find((entry) => entry.parent === page.id && entry.component) ?? page;
}
