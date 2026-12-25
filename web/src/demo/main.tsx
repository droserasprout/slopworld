//! Landing-page demo entry: the real client on `DemoDaemon` instead of a daemon.
//!
//! `?scene=NAME` picks what `scenes.ts` shows and replays. Every daemon request is answered
//! in the page and nothing is saved in the browser; only the jukebox reaches the network, for
//! the OST (`ost.ts`).

import "./memory-storage";
import { render } from "@solidjs/web";
import { workspaceCommands } from "../app/commands";
import { type AppContext, AppCtx, installApp } from "../app/context";
import { bindNotifications } from "../app/notifications";
import { createServices } from "../app/services";
import { Hub } from "../hub/hub";
import { SidebarModel } from "../sidebar/tree/model";
import { App } from "../ui/App";
import { applyAppearance } from "../ui/themes/themes";
import "../views/index";
import { installTouchMenus } from "../platform/touchMenu";
import { bindVisualViewport } from "../platform/viewport";
import { isKnownView } from "../views/registry";
import { bindPreferences } from "../views/settings/bindings";
import { CommandRegistry } from "../workspace/commands";
import { Workspace } from "../workspace/workspace";
import "../ui/theme.css";
import "../styles.css";
import { answerFontCatalog, DemoDaemon } from "./daemon";
import { holdOuterPage } from "./embed";
import { answerJukebox, ostPlayback } from "./ost";
import { runScene } from "./scenes";
import { World } from "./world";

holdOuterPage();
answerFontCatalog();
const daemon = new DemoDaemon();
const world = new World(daemon);
const hub = new Hub(daemon);
const services = createServices(hub, ostPlayback());
const workspace = new Workspace(isKnownView, services.preferences);
const commands = new CommandRegistry();
const sidebar = new SidebarModel(services, workspace);
const app: AppContext = { hub, workspace, commands, services, sidebar };
installApp(app);
commands.registerAll(workspaceCommands(app));
bindPreferences(app);
// Toasts as the daemon's notifications raise them; a demo never asks for system ones.
bindNotifications(app, {
  focused: () => true,
  present: () => true,
  canNotify: () => false,
  watch: () => undefined,
  show: () => undefined,
});
// A little smaller than the client's own default: the frame is smaller than a window.
services.preferences.set("device", "uiScale", 0.95);
applyAppearance(services.preferences);
installTouchMenus();
bindVisualViewport();
answerJukebox(services.jukebox);
hub.start();
// As in the real entry point: the app is reachable from the console.
(globalThis as { slopApp?: AppContext }).slopApp = app;

// The landing page ships the UI fonts next to the demo; system fonts are the fallback.
const fonts = document.createElement("style");
fonts.textContent = [
  ["Inter", "inter-latin-wght-normal.woff2", "100 900"],
  // The full faces, not the Latin subset: terminals draw box rules and bullets.
  ["JetBrains Mono", "jetbrains-mono-regular.woff2", "400"],
  ["JetBrains Mono", "jetbrains-mono-bold.woff2", "700"],
]
  .map(
    ([family, file, weight]) =>
      `@font-face{font-family:"${family}";src:url("${new URL(`../fonts/${file}`, location.href)}") format("woff2");font-weight:${weight};font-display:swap}`,
  )
  .join("");
document.head.append(fonts);

render(
  () => (
    <AppCtx value={app}>
      <App />
    </AppCtx>
  ),
  document.getElementById("root")!,
);

void runScene(new URLSearchParams(location.search).get("scene") ?? "hero", app, world);
