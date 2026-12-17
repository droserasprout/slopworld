// Press: drives the demo frame. Scene buttons load a scripted replay of the real client;
// the first click or key inside the frame (or "Take over") hands it to the visitor.

const DEMO = new URL("../../app/demo.html", location.href);
const DRIVE = "slop-demo-drive";

const frame = document.querySelector(".viewport iframe");
const viewport = frame.parentElement;
const screen = document.querySelector(".screen");
const status = document.querySelector(".state span");
const now = document.querySelector(".now");
const full = document.querySelector("#full");
const buttons = [...document.querySelectorAll("[data-scene]")];
let scene = "hero";

function url(name) {
  const u = new URL(DEMO);
  u.searchParams.set("scene", name);
  if (viewport.clientWidth < 640 && name !== "library") u.searchParams.set("sidebar", "0");
  return u.href;
}

function drive(on) {
  screen.classList.toggle("driving", on);
  status.textContent = on ? "You are driving" : "Replaying";
}

function play(name) {
  scene = name;
  drive(false);
  for (const b of buttons) b.setAttribute("aria-pressed", String(b.dataset.scene === name));
  const active = buttons.find((b) => b.dataset.scene === name);
  now.textContent = `${active.querySelector("b").textContent} / ${active.querySelector("span").textContent}`;
  full.href = new URL(`?scene=${name}`, DEMO).href;
  if (frame.contentWindow && frame.src) frame.contentWindow.location.replace(url(name));
  else frame.src = url(name);
}

// The demo stops replaying at the visitor's first trusted click or key; mirror that here.
frame.addEventListener("load", () => {
  const win = frame.contentWindow;
  for (const type of ["pointerdown", "keydown"]) {
    win.addEventListener(type, (e) => e.isTrusted && drive(true), { capture: true });
  }
});

for (const b of buttons) b.addEventListener("click", () => play(b.dataset.scene));
document.querySelector("#replay").addEventListener("click", () => play(scene));
document.querySelector("#take").addEventListener("click", () => {
  frame.contentWindow.postMessage(DRIVE, location.origin);
  drive(true);
  frame.focus({ preventScroll: true });
});

// The client wants about 1100px of room; below that, draw it larger and scale it down.
function fit() {
  const w = viewport.clientWidth;
  const h = viewport.clientHeight;
  const base = w < 640 ? w / 0.92 : Math.max(w, 1120);
  const s = w / base;
  frame.style.width = `${base}px`;
  frame.style.height = `${h / s}px`;
  frame.style.transform = `scale(${s})`;
}
// The client focuses its terminal as it loads. Until the visitor clicks into the frame,
// tabs into it or takes over, keep keys (scrolling, shortcuts) on this page, so a stray
// key neither types into the demo nor stops its replay.
let tabbing = false;
addEventListener("keydown", (e) => (tabbing = e.key === "Tab"), { capture: true });
addEventListener("pointerdown", () => (tabbing = false), { capture: true });
addEventListener("blur", () => setTimeout(() => {
  if (tabbing || document.activeElement !== frame || screen.classList.contains("driving")) return;
  frame.contentDocument?.activeElement?.blur?.();
  frame.blur();
  window.focus();
}));

new ResizeObserver(fit).observe(viewport);
fit();
play(scene);

for (const button of document.querySelectorAll("[data-copy]")) {
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(button.dataset.copy);
      button.textContent = "Copied";
    } catch {
      button.textContent = "Select ↖";
    }
    setTimeout(() => (button.textContent = "Copy"), 1600);
  });
}
