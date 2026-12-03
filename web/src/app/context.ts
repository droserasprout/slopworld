//! Application context: the long-lived owners every view can reach.
//!
//! `main.tsx` builds one context; components read it with `useApp()`. Feature
//! services live in `services.ts` and are created once per hub.

import { createContext, useContext } from "solid-js";
import type { Hub } from "../hub/hub";
import type { SidebarModel } from "../sidebar/tree/model";
import type { CommandRegistry } from "../workspace/commands";
import type { Workspace } from "../workspace/workspace";
import type { Services } from "./services";

export interface AppContext {
  readonly hub: Hub;
  readonly workspace: Workspace;
  readonly commands: CommandRegistry;
  readonly services: Services;
  readonly sidebar: SidebarModel;
}

export const AppCtx = createContext<AppContext>();

export function useApp(): AppContext {
  return useContext(AppCtx);
}

let installed: AppContext | null = null;

/** Make the context reachable from command handlers that run outside components. */
export function installApp(app: AppContext): void {
  installed = app;
}

export function currentApp(): AppContext {
  if (!installed) throw new Error("app context not installed");
  return installed;
}
