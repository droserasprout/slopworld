//! Apply desktop window preferences and coordinate cleanup when the client exits.

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { AppContext } from "../app/context";
import { Value } from "../hub/value";
import { describeError } from "../protocol/wire";
import { showAlert } from "../ui/kit/prompts";

export const windowError = new Value("");

export function bindWindow(app: AppContext): void {
  const { hub, services: { preferences, jukebox } } = app;
  const stop = () => {
    const device = preferences.layers.get().device;
    const generation = hub.generation;
    const radio = device.radioStopOnExit !== false ? jukebox.stopForExit() : Promise.resolve();
    if (device.stopSessionsOnExit !== true || !hub.connected) return radio;
    const sessions = hub.sessions.get().filter(({ host, runtime }) => !host && runtime?.alive);
    return Promise.allSettled([
      radio,
      ...sessions.map(({ name }) => hub.generation === generation
        ? hub.call("sessionStop", "POST", { params: { name }, keepalive: true })
        : undefined),
    ]);
  };

  if (hub.transport.kind === "browser") {
    const ask = (event: BeforeUnloadEvent) => {
      if (preferences.layers.get().device.askOnExit === false) return;
      event.preventDefault();
      event.returnValue = "";
    };
    const setPrompt = () => {
      window.removeEventListener("beforeunload", ask);
      if (preferences.layers.get().device.askOnExit !== false) window.addEventListener("beforeunload", ask);
    };
    preferences.layers.subscribe(setPrompt);
    setPrompt();
    window.addEventListener("pagehide", (event) => { if (!event.persisted) void stop(); });
    return;
  }

  const desktop = getCurrentWindow();
  let last: [boolean, boolean] | undefined;
  let update = Promise.resolve();
  let revision = 0;
  const apply = () => {
    const { fullscreen, inhibitScreensaver } = preferences.layers.get().device;
    const next: [boolean, boolean] = [fullscreen !== false, inhibitScreensaver !== false];
    if (last?.[0] === next[0] && last[1] === next[1]) return;
    last = next;
    const request = ++revision;
    update = update.then(async () => {
      if (request !== revision) return;
      try {
        await desktop.setFullscreen(next[0]);
        if (request !== revision) return;
        await invoke("window_inhibit_idle", { enabled: next[1] });
        if (request === revision) windowError.set("");
      } catch (error) {
        if (request === revision) windowError.set(describeError(error));
      }
    });
  };
  preferences.layers.subscribe(apply);
  apply();
  let closing = false;
  let asking = false;
  const close = async () => {
    if (closing) return;
    closing = true;
    try {
      await stop();
      await desktop.destroy();
    } catch (error) {
      windowError.set(describeError(error));
      closing = false;
    }
  };
  void desktop.onCloseRequested((event) => {
    event.preventDefault();
    if (closing || asking) return;
    if (preferences.layers.get().device.askOnExit === false) {
      void close();
      return;
    }
    asking = true;
    showAlert({ message: "Exit SlopWorld?", primary: "Exit", secondary: "Cancel",
      onPrimary: () => { asking = false; void close(); }, onSecondary: () => { asking = false; } });
  }).catch((error) => windowError.set(describeError(error)));
}
