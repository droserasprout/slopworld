//! Terminal commands registered with the workspace command palette.

import { createSignal } from "solid-js";
import type { Hub } from "../hub/hub";
import { DEFAULT_TERMINAL_FONT, setTerminalFont, terminalFontPreference } from "../platform/fonts";
import type { Command } from "../workspace/commands";
import { terminalLatency } from "./latency";

const [titles, setTitles] = createSignal<ReadonlyMap<string, string>>(new Map());

export function terminalTitle(name: string): string {
  return titles().get(name) ?? name;
}

export function terminalCommands(hub: Hub, isTerminalFocused: () => boolean): Command[] {
  const publish = () => {
    const liveTitles = hub.terminalTitles.get();
    const next = new Map<string, string>();
    for (const [name, title] of liveTitles) next.set(name, title === name ? name : `${name} · ${title}`);
    for (const { name, label, runtime } of hub.sessions.get()) {
      const display = label || name;
      const live = liveTitles.get(name) || runtime?.title;
      next.set(name, live && display !== live ? `${display} · ${live}` : display);
    }
    setTitles(next);
  };
  // The command registry, catalog and title-label adapter share the application lifetime.
  hub.sessions.subscribe(publish);
  hub.terminalTitles.subscribe(publish);
  publish();

  const step = (delta: number) => setTerminalFont({ size: terminalFontPreference.get().size + delta });
  return [
    { id: "terminal.zoom.in", title: "Increase font size", category: "Terminal", keys: ["Ctrl+="], enabled: isTerminalFocused, run: () => step(1) },
    { id: "terminal.zoom.out", title: "Decrease font size", category: "Terminal", keys: ["Ctrl+-"], enabled: isTerminalFocused, run: () => step(-1) },
    { id: "terminal.zoom.reset", title: "Reset font size", category: "Terminal", keys: ["Ctrl+0"], enabled: isTerminalFocused, run: () => setTerminalFont({ size: DEFAULT_TERMINAL_FONT.size }) },
    {
      id: "terminal.latency",
      title: "Toggle terminal latency recording",
      category: "Terminal",
      run: () => {
        terminalLatency.enabled = !terminalLatency.enabled;
        if (terminalLatency.enabled) terminalLatency.clear();
        else console.info("Terminal input-to-paint latency", terminalLatency.report());
      },
    },
  ];
}
