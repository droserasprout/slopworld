//! Entry point: pick the shell transport, build the long-lived owners, render.

import { render } from "@solidjs/web";
import { clientUpdate, watchBundleUpdates } from "./app/bundleUpdates";
import { workspaceCommands } from "./app/commands";
import { type AppContext, AppCtx, installApp } from "./app/context";
import { watchLayoutRedraw } from "./app/layoutRedraw";
import { bindNotifications } from "./app/notifications";
import { createServices } from "./app/services";
import { bindTerminalColors } from "./app/terminalColors";
import { Hub } from "./hub/hub";
import { guardMiddleClickPaste } from "./platform/clipboard";
import { suppressNativeContextMenu } from "./platform/contextMenu";
import { installTouchMenus } from "./platform/touchMenu";
import { bindVisualViewport } from "./platform/viewport";
import { bindWindow } from "./platform/window";
import { watchReaderFiles } from "./views/readers/readerRefresh";
import { closeEndedTerminals } from "./views/terminal/endedSessions";
import "./sidebar/index";
import { SidebarModel } from "./sidebar/tree/model";
import { selectTransport } from "./transport";
import { App } from "./ui/App";
import { applyAppearance } from "./ui/themes/themes";
import "./views/index";
import { isKnownView } from "./views/registry";
import { bindPreferences } from "./views/settings/bindings";
import { CommandRegistry } from "./workspace/commands";
import { Workspace } from "./workspace/workspace";
import "./ui/theme.css";
import "./styles.css";

const hub = new Hub(selectTransport());
const services = createServices(hub);
const workspace = new Workspace(isKnownView, services.preferences);
workspace.restore();
const commands = new CommandRegistry();
const sidebar = new SidebarModel(services, workspace);
const app: AppContext = { hub, workspace, commands, services, sidebar };
installApp(app);
commands.registerAll(workspaceCommands(app));
bindPreferences(app);
bindWindow(app);
bindVisualViewport();
guardMiddleClickPaste();
suppressNativeContextMenu();
installTouchMenus();
watchLayoutRedraw(app);
closeEndedTerminals(app);
bindNotifications(app);
watchReaderFiles(app);
watchBundleUpdates(() => clientUpdate.set(true));
applyAppearance(services.preferences);
bindTerminalColors(app);
hub.start();
(globalThis as { slopApp?: AppContext }).slopApp = app;

render(
  () => (
    <AppCtx value={app}>
      <App />
    </AppCtx>
  ),
  document.getElementById("root")!,
);
