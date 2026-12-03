//! Always-available playback controls and track notices in the status bar.

import { createEffect, onSettled } from "solid-js";
import { useApp } from "../../app/context";
import { useValue } from "../reactive";
import "./jukebox.css";

export function JukeboxStatus() {
  const app = useApp();
  const { jukebox, preferences } = app.services;
  const playback = useValue(jukebox.playback);
  const notice = useValue(jukebox.notice);
  const layers = useValue(preferences.layers);
  const canPlay = useValue(jukebox.canPlay);
  const active = () => playback().phase === "playing" || playback().phase === "starting";
  const action = () => active() ? "Pause" : playback().phase === "gesture" ? "Click to start" : "Play";
  const label = () => playback().title || playback().label || "Jukebox";

  createEffect(notice, (title) => {
    if (!title || !document.hidden || preferences.layers.get().device.desktopNotifications !== true
      || !("Notification" in globalThis) || Notification.permission !== "granted") return;
    try {
      new Notification("SlopWorld Jukebox", { body: title, tag: "slopworld-jukebox" });
    } catch {
      // Some webviews expose the API without supporting system alerts.
    }
  });

  onSettled(() => {
    const close = () => jukebox.closeLocal();
    window.addEventListener("pagehide", close);
    return () => {
      window.removeEventListener("pagehide", close);
      close();
    };
  });

  return (
    <div class="jukebox-status">
      <button type="button" class="jukebox-open" title={label()} aria-label={`Open jukebox · ${label()}`}
        onClick={() => app.workspace.open("jukebox", {}, { reuseBy: [] })}>
        <span aria-hidden="true">♫</span>
        <span class="jukebox-status-title">{label()}</span>
      </button>
      <button type="button" class="jukebox-toggle" title={action()} aria-label={action()} disabled={!canPlay()}
        onClick={() => jukebox.toggle()}>
        {playback().phase === "gesture" ? "Click to start" : active() ? "⏸" : "▶"}
      </button>
      <div class="jukebox-notice" role="status" aria-live="polite">{layers().device.showAlerts !== false ? notice() : ""}</div>
    </div>
  );
}
