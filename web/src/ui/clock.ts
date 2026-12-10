//! A shared half-minute clock for age labels ("5m", "3 hours ago"), so rows need no timers of their own.

import { createSignal, onSettled } from "solid-js";

// It runs while at least one component uses it.
const [now, setNow] = createSignal(Date.now());
let users = 0;
let timer: ReturnType<typeof setInterval> | undefined;

/** The current time in milliseconds, refreshed every 30 seconds while the caller is mounted. */
export function useMinuteClock(): () => number {
  onSettled(() => {
    if (users++ === 0) {
      setNow(Date.now());
      timer = setInterval(() => setNow(Date.now()), 30_000);
    }
    return () => {
      if (--users === 0) clearInterval(timer);
    };
  });
  return now;
}
