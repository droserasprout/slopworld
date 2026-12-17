// Type: the typed headline, the paper tape and the keys. Scene keys load a scripted replay
// of the real client; session keys hand the client to the visitor and open that tmux
// session's terminal through the client's own workspace (same origin, `window.slopApp`).

const DEMO = new URL("../../app/demo.html", location.href);
const DRIVE = "slop-demo-drive";
const still = matchMedia("(prefers-reduced-motion: reduce)").matches;

// ---- the typed headline: struck one character at a time, slightly uneven, two-colour ribbon ----

const h1 = document.querySelector("h1");
const words = h1.dataset.type;
const cursor = Object.assign(document.createElement("span"), { className: "cursor" });
const typed = document.createElement("span");
typed.setAttribute("aria-hidden", "true");
h1.append(typed, cursor);
const red = [words.indexOf("still"), words.indexOf("still") + 5];
let word = null;
[...words].forEach((ch, i) => {
  // Letters are inline blocks, so each word gets a wrapper that keeps it on one line.
  if (ch === " ") return typed.append(" "), (word = null);
  if (!word) typed.append((word = Object.assign(document.createElement("span"), { className: "word" })));
  const span = document.createElement("span");
  span.className = "ch" + (i >= red[0] && i < red[1] ? " red" : "");
  span.textContent = ch;
  span.style.transform = `translateY(${(Math.random() - 0.5) * 2.5}px) rotate(${(Math.random() - 0.5) * 1.6}deg)`;
  span.style.opacity = String(0.82 + Math.random() * 0.18);
  if (!still) span.hidden = true;
  word.append(span);
});
if (!still) {
  const chars = [...typed.querySelectorAll(".ch")];
  let i = 0;
  const strike = () => {
    if (i >= chars.length) return;
    const ch = chars[i++];
    ch.hidden = false;
    const gap = !ch.nextSibling;
    setTimeout(strike, gap ? 190 : 55 + Math.random() * 70);
  };
  setTimeout(strike, 500);
}

// ---- the paper tape: a log of the keys struck ----

const tape = document.querySelector("#tape");
function strikeTape(text, tone = "") {
  const span = document.createElement("span");
  if (tone) span.className = tone;
  span.textContent = text;
  tape.append(span);
  while (tape.childNodes.length > 40) tape.firstChild.remove();
}
strikeTape("slopworld ", "dim");

// ---- the demo window ----

const frame = document.querySelector(".viewport iframe");
const viewport = frame.parentElement;
const machine = document.querySelector(".machine");
const lamp = document.querySelector(".lamp span");
const full = document.querySelector("#full");
const sceneKeys = [...document.querySelectorAll("[data-scene]")];
const sessionKeys = [...document.querySelectorAll("[data-session]")];
let scene = "hero";

function url(name) {
  const u = new URL(DEMO);
  u.searchParams.set("scene", name);
  if (viewport.clientWidth < 640 && name !== "library") u.searchParams.set("sidebar", "0");
  return u.href;
}

function drive(on, what = "") {
  machine.classList.toggle("driving", on);
  lamp.textContent = on
    ? `You have the controls${what ? ` · ${what}` : ""} · ↵ replays the scene`
    : "Replaying sample data · click inside to take over";
}

function play(name) {
  scene = name;
  drive(false);
  for (const k of sceneKeys) k.setAttribute("aria-pressed", String(k.dataset.scene === name));
  full.href = new URL(`?scene=${name}`, DEMO).href;
  if (frame.src) frame.contentWindow.location.replace(url(name));
  else frame.src = url(name);
}

function takeOver() {
  frame.contentWindow?.postMessage(DRIVE, location.origin);
  drive(true);
  frame.focus({ preventScroll: true });
}

/** Open a session's terminal in the client, as a click on it in the sidebar would. */
function openSession(name) {
  const app = frame.contentWindow?.slopApp;
  takeOver();
  drive(true, `session ${name}`);
  try {
    app.workspace.open("terminal", { session: name }, { reuseBy: ["session"] });
  } catch {
    lamp.textContent = "The window is still loading · press the key again";
  }
}

frame.addEventListener("load", () => {
  for (const type of ["pointerdown", "keydown"]) {
    frame.contentWindow.addEventListener(type, (e) => e.isTrusted && drive(true), { capture: true });
  }
});

for (const k of sceneKeys) k.addEventListener("click", () => { play(k.dataset.scene); strikeTape(`${k.dataset.kbd.toUpperCase()}:${k.dataset.scene} `); });
for (const k of sessionKeys) k.addEventListener("click", () => { openSession(k.dataset.session); strikeTape(`${k.dataset.kbd}:${k.dataset.session} `, "red"); });
document.querySelector("#replay").addEventListener("click", () => { play(scene); strikeTape("↵ ", "dim"); });
document.querySelector("#take").addEventListener("click", () => { takeOver(); strikeTape("T:take-over ", "red"); });
document.querySelector("#space").addEventListener("click", () => { takeOver(); strikeTape("␣ ", "dim"); });

// ---- the page keyboard: the same keys, struck from the visitor's own ----

const byKbd = new Map([...document.querySelectorAll(".keyboard [data-kbd]")].map((k) => [k.dataset.kbd, k]));
addEventListener("keydown", (e) => {
  if (e.ctrlKey || e.metaKey || e.altKey || e.repeat) return;
  if (e.target.closest?.("input, textarea, select, [contenteditable]")) return;
  const name = e.key === "Enter" && e.target === document.body ? "r" : e.key.toLowerCase();
  const key = byKbd.get(name);
  if (!key) return;
  e.preventDefault();
  key.classList.add("down");
  setTimeout(() => key.classList.remove("down"), 110);
  key.click();
});

// ---- session lamps: read the client's own session list ----

function lamps() {
  let sessions;
  try {
    sessions = frame.contentWindow?.slopApp?.hub.sessions.get();
  } catch {
    return;
  }
  if (!sessions) return;
  for (const k of sessionKeys) {
    const s = sessions.find((each) => each.name === k.dataset.session);
    const state = s?.runtime?.state || (s?.runtime?.alive ? "shell" : "down");
    k.querySelector(".led").dataset.state = s ? state : "";
    k.title = s ? `${k.dataset.session}: ${state === "shell" ? "shell" : state}` : k.dataset.session;
  }
}
setInterval(lamps, 1200);

// The client focuses its terminal as it loads. Until the visitor clicks into the frame,
// tabs into it or takes over, keep keys (scrolling, shortcuts) on this page, so a stray
// key neither types into the demo nor stops its replay.
let tabbing = false;
addEventListener("keydown", (e) => (tabbing = e.key === "Tab"), { capture: true });
addEventListener("pointerdown", () => (tabbing = false), { capture: true });
addEventListener("blur", () => setTimeout(() => {
  if (tabbing || document.activeElement !== frame || machine.classList.contains("driving")) return;
  frame.contentDocument?.activeElement?.blur?.();
  frame.blur();
  window.focus();
}));

// ---- scale the client into the window ----

function fit() {
  const w = viewport.clientWidth;
  const base = w < 640 ? w / 0.92 : Math.max(w, 1120);
  const s = w / base;
  frame.style.width = `${base}px`;
  frame.style.height = `${viewport.clientHeight / s}px`;
  frame.style.transform = `scale(${s})`;
}
new ResizeObserver(fit).observe(viewport);
fit();
play(scene);

for (const button of document.querySelectorAll("[data-copy]")) {
  const label = button.querySelector("span");
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(button.dataset.copy);
      label.textContent = "copied";
    } catch {
      label.textContent = "select it";
    }
    setTimeout(() => (label.textContent = "copy"), 1600);
  });
}
