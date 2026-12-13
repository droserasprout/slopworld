//! A link to a page outside the app. A browser opens it in a new tab itself; the desktop
//! webview has no new-window handler, so a plain `target="_blank"` click would do nothing
//! there, and the click goes to the system opener (`openUrl`) instead.

import type { JSX } from "@solidjs/web";
import { useApp } from "../../app/context";
import { openUrl } from "../../terminal/links";
import { fail } from "./failure";

export function ExternalLink(props: { href: string; class?: string; children: JSX.Element }) {
  const { hub } = useApp();
  return (
    <a
      class={props.class}
      href={props.href}
      target="_blank"
      rel="noopener noreferrer"
      onClick={(event) => {
        if (hub.transport.kind === "browser") return;
        event.preventDefault();
        void openUrl("tauri", props.href).catch((error: unknown) => fail("Could not open the link", error));
      }}
    >
      {props.children}
    </a>
  );
}
