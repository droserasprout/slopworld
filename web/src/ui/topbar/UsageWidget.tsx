//! Provider usage in the top bar: one pill with a chip per icon, holding the figures of
//! the polled windows that wear it, such as a provider's session and weekly. It opens a
//! card with each window's bar, amount, reset countdown and status, and a Settings row. Figures come from `usageFormat`.

import { createSignal, For, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { usageIconGroups, usageIconSlots, usageName } from "../../app/services/usageAppearance";
import {
  amountText,
  chipText,
  footerText,
  resetText,
  rowProblem,
  rowStale,
  shownPercent,
  statusLines,
  usageTone,
  windowTick,
} from "../../app/services/usageFormat";
import type { UsageRow } from "../../protocol/gen/slopworld_pb";
import { openSettings } from "../../views/settings/SettingsView";
import { Icon } from "../kit/Icon";
import { useValue } from "../reactive";
import "./usage.css";

/** Countdowns move by the minute; a 15 s tick keeps them close without churn. */
const TICK_MS = 15_000;

export function UsageWidget() {
  const app = useApp();
  const { usage, preferences } = app.services;
  const layers = useValue(preferences.layers);
  const snapshot = useValue(usage.value);
  const status = useValue(usage.hub.status);
  const [now, setNow] = createSignal(Date.now());
  const [open, setOpen] = createSignal(false);
  let root!: HTMLDivElement;
  onSettled(() => usage.retain());
  onSettled(() => {
    const tick = setInterval(() => setNow(Date.now()), TICK_MS);
    return () => clearInterval(tick);
  });
  // The card closes on a press outside it or Escape, like a menu.
  onSettled(() => {
    const press = (event: PointerEvent) => {
      if (open() && !root.contains(event.target as Node)) setOpen(false);
    };
    const key = (event: KeyboardEvent) => {
      if (open() && event.key === "Escape") {
        event.preventDefault();
        setOpen(false);
      }
    };
    document.addEventListener("pointerdown", press, true);
    window.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("pointerdown", press, true);
      window.removeEventListener("keydown", key);
    };
  });

  const device = () => layers().device;
  const spent = () => device().usageSpent === true;
  const rows = () => (device().statusbarUsage === false ? [] : (snapshot()?.rows ?? []).filter(({ poll }) => poll));
  const icons = () =>
    usageIconSlots(
      device(),
      rows().map(({ key }) => key),
      (snapshot()?.catalog ?? []).map(({ key }) => key),
    );
  const groups = () => {
    const slots = icons();
    return usageIconGroups(rows(), (row) => slots.get(row.key));
  };
  const name = (row: UsageRow) => usageName(device(), row.key) || row.label;
  const stale = (row: UsageRow) => status().kind !== "connected" || (!!snapshot() && rowStale(snapshot()!, row, now()));
  const tip = (row: UsageRow) => {
    const value = snapshot();
    if (!value) return name(row);
    return [name(row), resetText(value, row, now()), ...statusLines(value, row, now())].filter(Boolean).join("\n");
  };

  return (
    <Show when={rows().length}>
      <div class="usage-widget" ref={root}>
        <button
          type="button"
          class="usage-pill"
          aria-haspopup="dialog"
          aria-expanded={open() ? "true" : "false"}
          aria-label="Usage"
          onClick={() => setOpen(!open())}
        >
          <For each={groups()} keyed={(group) => group.slot ?? group.rows[0]!.key}>
            {(group) => (
              <span class="usage-chip">
                <Show when={group().slot}>{(slot) => <Icon slot={slot()} />}</Show>
                <For each={group().rows} keyed={(row) => row.key}>
                  {(row, index) => (
                    <>
                      <Show when={index() > 0}>
                        <i class="usage-chip-sep" aria-hidden="true" />
                      </Show>
                      <span
                        class={["usage-chip-figure", { stale: stale(row()), unsaid: !row().window }]}
                        title={tip(row())}
                      >
                        {chipText(row().window, spent())}
                      </span>
                    </>
                  )}
                </For>
              </span>
            )}
          </For>
        </button>
        <Show when={open()}>
          <div class="usage-card" role="dialog" aria-label="Usage">
            <For each={rows()} keyed={(row) => row.key}>
              {(row) => (
                <UsageCardRow row={row()} name={name(row())} spent={spent()} stale={stale(row())} now={now()} />
              )}
            </For>
            <Show when={snapshot() && footerText(snapshot()!, now())}>
              {(text) => <p class="usage-card-footer">{text()}</p>}
            </Show>
            <hr />
            <button
              type="button"
              class="usage-card-action"
              onClick={() => {
                setOpen(false);
                openSettings(app, "usage");
              }}
            >
              Settings
            </button>
          </div>
        </Show>
      </div>
    </Show>
  );
}

function UsageCardRow(props: { row: UsageRow; name: string; spent: boolean; stale: boolean; now: number }) {
  const {
    services: { usage },
  } = useApp();
  const snapshot = useValue(usage.value);
  const window = () => props.row.window;
  const percent = () => (window() ? shownPercent(window()!, props.spent) : 0);
  const tick = () => {
    const shown = snapshot();
    return shown ? windowTick(shown, props.row, props.now) : undefined;
  };
  return (
    <section class={["usage-card-row", { stale: props.stale }]} aria-label={props.name}>
      <header>
        <strong>{props.name}</strong>
        <span class="usage-card-figure">
          <Show when={window()} fallback="...">{`${percent().toFixed(1)}%`}</Show>
        </span>
      </header>
      <Show when={window()}>
        {(shown) => (
          <div
            class={["usage-bar", usageTone(shown()), { left: !props.spent }]}
            role="meter"
            aria-valuemin="0"
            aria-valuemax="100"
            aria-valuenow={Math.round(percent())}
            aria-label={`${props.name} ${props.spent ? "spent" : "left"}`}
          >
            <span style={{ width: `${Math.min(100, Math.max(0, percent()))}%` }} />
            <Show when={tick() !== undefined}>
              <i
                class="usage-bar-tick"
                style={{ left: `${tick()}%` }}
                title={`You're here: ${Math.round(tick()!)}% of the window gone`}
              />
            </Show>
          </div>
        )}
      </Show>
      <Show when={window() && amountText(window()!, props.spent)}>{(text) => <p>{text()}</p>}</Show>
      <Show when={snapshot() && resetText(snapshot()!, props.row, props.now)}>{(text) => <p>{text()}</p>}</Show>
      <Show when={snapshot() && rowProblem(snapshot()!, props.row)}>
        {(text) => <p class="usage-card-status">{text()}</p>}
      </Show>
    </section>
  );
}
