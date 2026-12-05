//! Entry point: pick the shell transport, build the long-lived owners, render.

import { render } from "@solidjs/web";
import { workspaceCommands } from "./app/commands";
import { AppCtx, installApp, type AppContext } from "./app/context";
import { watchBundleUpdates } from "./app/bundleUpdates";
import { watchLayoutRedraw } from "./app/layoutRedraw";
import { watchReaderPanes } from "./views/readers/hostReaders";
import { watchReaderFiles } from "./views/readers/readerRefresh";
import { createServices } from "./app/services";
import { Hub } from "./hub/hub";
import { guardMiddleClickPaste } from "./platform/clipboard";
import { suppressNativeContextMenu } from "./platform/contextMenu";
import { bindWindow } from "./platform/window";
import "./sidebar/index";
import { SidebarModel } from "./sidebar/tree/model";
import { selectTransport } from "./transport";
import { App } from "./ui/App";
import { showAlert } from "./ui/kit/prompts";
import { applyAppearance } from "./ui/themes/themes";
import "./views/index";
import { bindPreferences } from "./views/settings/bindings";
import { isKnownView } from "./views/registry";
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
guardMiddleClickPaste();
suppressNativeContextMenu();
watchLayoutRedraw(app);
watchReaderPanes(app);
watchReaderFiles(app);
watchBundleUpdates(() => showAlert({
  title: "Client updated",
  message: "A newer build of the web client is available. Reload to use it?",
  primary: "Reload",
  onPrimary: () => location.reload(),
  secondary: "Later",
}));
applyAppearance(services.preferences);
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
