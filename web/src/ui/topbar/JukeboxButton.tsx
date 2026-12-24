//! The jukebox in the top bar: one button that opens its menu, lit while it plays and named
//! by the song in its tip. Track notices show here, and as system notifications while the
//! page is hidden.

import { createEffect } from "solid-js";
import { useApp } from "../../app/context";
import { openJukeboxMenu } from "../../views/jukebox/jukeboxMenu";
import { Icon } from "../kit/Icon";
import { useValue } from "../reactive";
import "./topbar.css";

export function JukeboxButton() {
  const app = useApp();
  const { jukebox, preferences } = app.services;
  const playback = useValue(jukebox.playback);
  const notice = useValue(jukebox.notice);
  const layers = useValue(preferences.layers);
  // The song alone for the OST, else the source above it.
  const tip = () => {
    const { phase, title, label } = playback();
    if (phase === "gesture") return "Jukebox: click, then Play, to start";
    if (phase !== "playing" || !title) return "Jukebox";
    return label === "OST" ? `♪ ${title}` : `◉ ${label}\n♪ ${title}`;
  };

  createEffect(notice, (title) => {
    if (
      !title ||
      !document.hidden ||
      preferences.layers.get().device.desktopNotifications !== true ||
      !("Notification" in globalThis) ||
      Notification.permission !== "granted"
    )
      return;
    try {
      new Notification("SlopWorld Jukebox", { body: title, tag: "slopworld-jukebox" });
    } catch {
      // Some webviews expose the API without supporting system alerts.
    }
  });

  return (
    <>
      <button
        type="button"
        class={["topbar-button", { playing: playback().phase === "playing" }]}
        aria-label="Jukebox"
        title={tip()}
        aria-haspopup="menu"
        onClick={(event) => openJukeboxMenu(app, event.currentTarget)}
      >
        <Icon slot="music" />
      </button>
      <div class="jukebox-notice" role="status" aria-live="polite">
        {layers().device.showAlerts !== false ? notice() : ""}
      </div>
    </>
  );
}
