//! The reload offer for a newer client build (`app/bundleUpdates.ts`).

import { Show } from "solid-js";
import { clientUpdate } from "../../app/bundleUpdates";
import { useValue } from "../reactive";
import "./topbar.css";

export function UpdateOffer() {
  const update = useValue(clientUpdate);
  return (
    <Show when={update()}>
      <button
        type="button"
        class="update-offer"
        title="A newer build of the web client is available"
        onClick={() => location.reload()}
      >
        Update available · Reload
      </button>
    </Show>
  );
}
