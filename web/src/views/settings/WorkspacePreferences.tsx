//! Shell displays controlled by notification and clock preferences.

import { createSignal, onSettled, Show } from "solid-js";
import { useApp } from "../../app/context";
import { useValue } from "../../ui/reactive";

export function WorkspaceClock() {
  const layers = useValue(useApp().services.preferences.layers);
  const [now, setNow] = createSignal(new Date());
  onSettled(() => {
    const timer = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(timer);
  });
  const display = () => {
    const { statusbarClock, timeZone } = layers().device;
    if (statusbarClock !== "24h" && statusbarClock !== "12h") return "";
    const options: Intl.DateTimeFormatOptions = {
      hour: "numeric", minute: "2-digit",
      hourCycle: statusbarClock === "12h" ? "h12" : "h23",
    };
    try {
      return new Intl.DateTimeFormat(undefined, {
        ...options, timeZone: typeof timeZone === "string" && timeZone !== "auto" ? timeZone || undefined : undefined,
      }).format(now());
    } catch {
      return new Intl.DateTimeFormat(undefined, options).format(now());
    }
  };
  return <Show when={display()}>{(formatted) => <time class="statusbar-clock">{formatted()}</time>}</Show>;
}

export function WorkspaceAlerts() {
  const { hub, services: { preferences } } = useApp();
  const layers = useValue(preferences.layers);
  const [message, setMessage] = createSignal("");
  onSettled(() => {
    let previous = new Set<string>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const publish = () => {
      const alerts = hub.sessions.get().filter(({ runtime }) => runtime?.bell === true);
      const fresh = alerts.filter(({ name, runtime }) => !previous.has(`${name}/${runtime?.runId ?? 0n}`));
      previous = new Set(alerts.map(({ name, runtime }) => `${name}/${runtime?.runId ?? 0n}`));
      const { shared, device } = preferences.layers.get();
      if (shared.terminalBell === false || !fresh.length) return;
      const text = fresh.map(({ name, label }) => label || name).join(", ");
      if (device.showAlerts !== false) {
        setMessage(`Terminal bell · ${text}`);
        clearTimeout(timer);
        timer = setTimeout(() => setMessage(""), 6000);
      }
    };
    previous = new Set(hub.sessions.get().filter(({ runtime }) => runtime?.bell)
      .map(({ name, runtime }) => `${name}/${runtime?.runId ?? 0n}`));
    const off = hub.sessions.subscribe(publish);
    return () => { off(); clearTimeout(timer); };
  });
  return <Show when={layers().device.showAlerts !== false && layers().shared.terminalBell !== false && message()}>
    <div class="workspace-alert" role="status">{message()}</div>
  </Show>;
}
