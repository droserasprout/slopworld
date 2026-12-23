//! The top bar's screens, by name. A second click on the shown one goes back.

import { For, Show } from "solid-js";
import { useApp } from "../../app/context";
import { Icon } from "../kit/Icon";
import { useValue } from "../reactive";
import { SCREEN_LINKS, type useScreenNav } from "./screenNav";

export function ScreenTabs(props: { nav: ReturnType<typeof useScreenNav> }) {
  const app = useApp();
  const layers = useValue(app.services.preferences.layers);
  const links = () => SCREEN_LINKS.filter(({ id }) => id !== "board" || layers().device.statusbarBoard !== false);
  return (
    <nav class="screen-nav" aria-label="Screens">
      <For each={links()} keyed={({ id }) => id}>
        {(link) => {
          const badge = () => props.nav.badge(link().id);
          const label = () => [link().title, badge()?.tip].filter(Boolean).join(": ");
          return (
            <button
              type="button"
              class={["screen-link", { active: props.nav.current() === link().id }]}
              aria-current={props.nav.current() === link().id ? "page" : undefined}
              aria-label={label()}
              title={`${label()}${app.commands.keysFor(link().command).length ? ` (${app.commands.keysFor(link().command)[0]})` : ""}`}
              onClick={() => app.commands.run(link().command)}
            >
              <Icon slot={link().icon} />
              <span class="screen-link-name">{link().title}</span>
              <Show when={badge()}>
                {(shown) => <span class={["screen-badge", { dot: !shown().text }]}>{shown().text}</span>}
              </Show>
            </button>
          );
        }}
      </For>
    </nav>
  );
}
