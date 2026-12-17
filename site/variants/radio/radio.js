// Radio landing: a shortwave receiver whose stations are the demo client's scenes.
// The dial, the presets, the knob and the station log all tune the same receiver;
// the iframe below is the real client replaying sample data until a visitor clicks into it.

const STATIONS = [
  {
    scene: "hero", name: "Terminals", freq: 7.2, band: "41 m",
    blurb: "A lead agent fixes a bug and hands the review to a worker, while the tests rerun in the pane below.",
    log: "Every agent and shell in its own persistent tmux session. Split panes, keep tabs, and type into any of them.",
  },
  {
    scene: "board", name: "Board", freq: 9.45, band: "31 m",
    blurb: "Cards cross the board on their own as each agent reports progress.",
    log: "A board per project. Agents take cards, tick checklists and move them along through slopctl.",
  },
  {
    scene: "card", name: "Task", freq: 11.8, band: "25 m",
    blurb: "One card: its checklist, the discussion, a screenshot and the worktree the agent works in.",
    log: "Hand a task to a worker agent and get the result back in its mailbox, with the history on the card.",
  },
  {
    scene: "git", name: "Changes", freq: 13.65, band: "22 m",
    blurb: "Read the patch, stage the files you trust, then read the next one.",
    log: "Review diffs from each worktree, stage files and commit, without leaving the terminals.",
  },
  {
    scene: "preview", name: "Sandbox", freq: 15.3, band: "19 m",
    blurb: "Before an agent starts, see which folders it can read, which it can write, and which networks it can reach.",
    log: "Bubblewrap keeps your SSH keys and other projects out of reach. Network access is set per agent.",
  },
  {
    scene: "library", name: "Library", freq: 17.7, band: "16 m",
    blurb: "Saved prompts and shell commands, one click away in the sidebar.",
    log: "Keep the prompts and commands you repeat. Run them in a project, or start a short-lived agent for one errand.",
  },
];
// Broadcast bands drawn on the dial, in MHz.
const BANDS = [[5.9, 6.2, "49 m"], [7.2, 7.45, "41 m"], [9.4, 9.9, "31 m"], [11.6, 12.1, "25 m"],
  [13.57, 13.87, "22 m"], [15.1, 15.8, "19 m"], [17.48, 17.9, "16 m"]];
const LOW = 5.4;
const HIGH = 18.6;
const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;

const $ = (selector) => document.querySelector(selector);
const dial = $("#dial");
const scale = $("#scale");
const needle = $("#needle");
const screen = $("#screen");
const frame = $("#client");
const knob = $("#knob");
const presets = $("#presets");
const take = $("#take");
const svgNS = "http://www.w3.org/2000/svg";

let current = 0;
let freq = STATIONS[0].freq;
let driving = false;

// ---- Dial scales ---------------------------------------------------------------
// Redrawn at the dial's pixel width, so the lettering never stretches.
const fx = (f, width) => 28 + ((f - LOW) / (HIGH - LOW)) * (width - 56);
function el(name, attrs, text) {
  const node = document.createElementNS(svgNS, name);
  for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
  if (text !== undefined) node.textContent = text;
  return node;
}
function drawScale() {
  const width = Math.max(320, Math.round(dial.clientWidth));
  const narrow = width < 640;
  scale.setAttribute("viewBox", `0 0 ${width} 168`);
  scale.replaceChildren();
  const ticks = el("g", { class: "ticks" });
  // Row 1: megahertz, a long tick each whole number and a short one each 0.2.
  for (let tenth = Math.ceil(LOW * 5); tenth <= HIGH * 5; tenth++) {
    const f = tenth / 5;
    const x = fx(f, width);
    const whole = tenth % 5 === 0;
    ticks.append(el("line", { x1: x, x2: x, y1: 40, y2: whole ? 20 : 31 }));
    if (whole && (!narrow || f % 2 === 0)) scale.append(el("text", { x, y: 14, class: "num" }, f));
  }
  scale.append(el("text", { x: 10, y: 14, class: "unit", "text-anchor": "start" }, "MHz"));
  scale.append(ticks);
  scale.append(el("line", { x1: 18, x2: width - 18, y1: 40, y2: 40, class: "rule" }));
  // Row 2: broadcast bands with their metre names.
  for (const [from, to, label] of BANDS) {
    const x1 = fx(from, width);
    const x2 = fx(to, width);
    scale.append(el("rect", { x: x1, y: 50, width: Math.max(3, x2 - x1), height: 7, class: "band" }));
    if (!narrow) scale.append(el("text", { x: (x1 + x2) / 2, y: 72, class: "metre" }, label));
  }
  // Row 3: the stations, each with a mark the needle can stop on.
  STATIONS.forEach((station, i) => {
    const x = fx(station.freq, width);
    const group = el("g", { class: "mark" + (i === current ? " on" : ""), "data-i": i });
    group.append(el("path", { d: `M${x - 5} 92 L${x + 5} 92 L${x} 84 Z` }));
    group.append(el("text", { x, y: 110, class: "stn" }, narrow ? String(i + 1) : station.name.toUpperCase()));
    scale.append(group);
  });
  // Row 4: an old logging scale, 0 to 100, finer towards the top.
  const log = el("g", { class: "ticks fine" });
  for (let n = 0; n <= 100; n += narrow ? 5 : 2) {
    const x = 28 + Math.log10(1 + (n / 100) * 9) * (width - 56);
    const major = n % 10 === 0;
    log.append(el("line", { x1: x, x2: x, y1: 126, y2: major ? 140 : 133 }));
    if (major && (!narrow || n % 20 === 0)) scale.append(el("text", { x, y: 156, class: "num small" }, n));
  }
  scale.append(el("line", { x1: 18, x2: width - 18, y1: 126, y2: 126, class: "rule" }));
  scale.append(log);
  placeNeedle(false);
}

function placeNeedle(animate = true) {
  const width = dial.clientWidth;
  needle.style.transition = animate && !reduced ? "" : "none";
  needle.style.transform = `translateX(${fx(freq, width)}px)`;
}

// ---- Signal meter --------------------------------------------------------------
const meterNeedle = $("#meterNeedle");
(function drawMeter() {
  const ticks = $("#meterTicks");
  const labels = ["1", "3", "5", "7", "9", "+20", "+40"];
  labels.forEach((label, i) => {
    const angle = ((-58 + (i * 116) / (labels.length - 1)) * Math.PI) / 180;
    const x = 110 + Math.sin(angle) * 90;
    const y = 112 - Math.cos(angle) * 90;
    const xo = 110 + Math.sin(angle) * 100;
    const yo = 112 - Math.cos(angle) * 100;
    ticks.append(el("line", { x1: x, y1: y, x2: xo, y2: yo, class: i > 4 ? "hot" : "" }));
    ticks.append(el("text", { x: 110 + Math.sin(angle) * 74, y: 116 - Math.cos(angle) * 74, class: i > 4 ? "hot" : "" }, label));
  });
})();
let signal = 0.8;
function strength() {
  const nearest = Math.min(...STATIONS.map((station) => Math.abs(station.freq - freq)));
  return Math.max(0.05, 1 - nearest / 0.9);
}
function drawSignal() {
  const wobble = reduced ? 0 : (Math.random() - 0.5) * 0.05;
  const level = Math.min(1, Math.max(0, signal * (driving ? 1 : 0.86) + wobble));
  meterNeedle.style.transform = `rotate(${-58 + level * 116}deg)`;
}
setInterval(drawSignal, 160);

// ---- Static between stations ------------------------------------------------------
const noise = $("#static");
const ctx = noise.getContext("2d");
let hiss = 0;
function crackle() {
  if (!screen.classList.contains("tuning")) return (hiss = 0);
  const image = ctx.createImageData(noise.width, noise.height);
  for (let i = 0; i < image.data.length; i += 4) {
    const v = Math.random() * 120;
    image.data[i] = v * 0.95;
    image.data[i + 1] = v;
    image.data[i + 2] = v * 0.7;
    image.data[i + 3] = 255;
  }
  ctx.putImageData(image, 0, 0);
  hiss = requestAnimationFrame(crackle);
}
function tuningNoise(on) {
  screen.classList.toggle("tuning", on);
  if (on && !hiss && !reduced) hiss = requestAnimationFrame(crackle);
}

// ---- Client frame ----------------------------------------------------------------
const narrow = () => screen.clientWidth < 640;
function fit() {
  const width = screen.clientWidth;
  const logical = narrow() ? Math.max(360, width / 0.92) : Math.max(1180, width);
  const ratio = width / logical;
  frame.style.width = `${logical}px`;
  frame.style.height = `${screen.clientHeight / ratio}px`;
  frame.style.transform = `scale(${ratio})`;
}
function sceneURL(scene) {
  const url = new URL("../../app/demo.html", location.href);
  url.searchParams.set("scene", scene);
  if (narrow() && scene !== "library") url.searchParams.set("sidebar", "0");
  return url.href;
}
function load() {
  const { scene } = STATIONS[current];
  setDriving(false);
  tuningNoise(true);
  $("#expand").href = new URL(`../../app/demo.html?scene=${scene}`, location.href).href;
  frame.contentWindow.location.replace(sceneURL(scene));
}
frame.addEventListener("load", () => {
  // The client hands itself to the visitor at their first click or key (web/src/demo/scenes.ts).
  const win = frame.contentWindow;
  for (const type of ["pointerdown", "keydown"]) {
    win.addEventListener(type, (event) => event.isTrusted && setDriving(true), { capture: true });
  }
  setTimeout(() => tuningNoise(false), reduced ? 0 : 280);
});
function setDriving(on) {
  driving = on;
  document.body.classList.toggle("driving", on);
  $("#mode").textContent = on ? "You have the controls" : "Replaying sample data";
  take.querySelector("b").textContent = on ? "You’re driving" : "Playing sample session";
  take.querySelector("small").textContent = on ? "Replay to hand it back" : "Click anywhere inside to take over";
}
$("#replay").onclick = load;

// ---- Tuning ----------------------------------------------------------------------
function tune(index, { scroll = false } = {}) {
  index = (index + STATIONS.length) % STATIONS.length;
  const changed = index !== current;
  current = index;
  freq = STATIONS[index].freq;
  signal = 1;
  placeNeedle();
  const station = STATIONS[index];
  $("#band").textContent = `Preset ${index + 1} · ${station.band} band`;
  $("#station").textContent = station.name;
  $("#freq").textContent = `${station.freq.toFixed(2)} MHz`;
  $("#blurb").textContent = station.blurb;
  knob.style.setProperty("--turn", `${((freq - LOW) / (HIGH - LOW)) * 300 - 150}deg`);
  knob.setAttribute("aria-valuenow", index + 1);
  knob.setAttribute("aria-valuetext", station.name);
  for (const button of presets.children) button.setAttribute("aria-checked", button.dataset.i == index);
  for (const mark of scale.querySelectorAll(".mark")) mark.classList.toggle("on", mark.dataset.i == index);
  for (const row of document.querySelectorAll("#logList li")) row.classList.toggle("on", row.dataset.i == index);
  history.replaceState(null, "", "#" + station.scene);
  if (changed) load();
  if (scroll) dial.scrollIntoView({ behavior: reduced ? "auto" : "smooth", block: "start" });
}
const nearestTo = (f) =>
  STATIONS.reduce((best, station, i) => (Math.abs(station.freq - f) < Math.abs(STATIONS[best].freq - f) ? i : best), 0);

// Presets: piano keys under the screen.
STATIONS.forEach((station, i) => {
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("role", "radio");
  button.dataset.i = i;
  button.innerHTML = `<small>${i + 1}</small><b>${station.name}</b><span>${station.freq.toFixed(2)}</span>`;
  button.onclick = () => tune(i);
  presets.append(button);
});
presets.addEventListener("keydown", (event) => {
  const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
  if (!step) return;
  event.preventDefault();
  tune(current + step);
  presets.children[current].focus();
});

// The station log further down tunes the same set.
const logList = $("#logList");
STATIONS.forEach((station, i) => {
  const row = document.createElement("li");
  row.dataset.i = i;
  row.innerHTML = `<span class="f">${station.freq.toFixed(2)}<small>MHz</small></span>
    <div><h3>${station.name}</h3><p>${station.log}</p></div>
    <button type="button">Tune in ▸</button>`;
  row.querySelector("button").onclick = () => tune(i, { scroll: true });
  logList.append(row);
});

// Clicking the dial glass tunes to the nearest station.
dial.addEventListener("click", (event) => {
  const box = dial.getBoundingClientRect();
  const f = LOW + ((event.clientX - box.left - 28) / (box.width - 56)) * (HIGH - LOW);
  tune(nearestTo(f));
});

// The knob sweeps the needle freely; letting go locks on the nearest station.
let drag = null;
knob.addEventListener("pointerdown", (event) => {
  drag = { x: event.clientX, y: event.clientY, f: freq };
  knob.setPointerCapture(event.pointerId);
  needle.style.transition = "none";
});
knob.addEventListener("pointermove", (event) => {
  if (!drag) return;
  const delta = (event.clientX - drag.x - (event.clientY - drag.y)) / 160;
  freq = Math.min(HIGH, Math.max(LOW, drag.f + delta * (HIGH - LOW) * 0.5));
  signal = strength();
  tuningNoise(signal < 0.75);
  knob.style.setProperty("--turn", `${((freq - LOW) / (HIGH - LOW)) * 300 - 150}deg`);
  needle.style.transform = `translateX(${fx(freq, dial.clientWidth)}px)`;
  $("#freq").textContent = `${freq.toFixed(2)} MHz`;
});
const release = () => {
  if (!drag) return;
  const moved = Math.abs(freq - drag.f) > 0.05;
  drag = null;
  needle.style.transition = "";
  const target = nearestTo(freq);
  if (moved && target === current) {
    freq = STATIONS[current].freq;
    placeNeedle();
    tuningNoise(false);
    $("#freq").textContent = `${freq.toFixed(2)} MHz`;
    signal = 1;
  } else if (moved) tune(target);
};
knob.addEventListener("pointerup", release);
knob.addEventListener("pointercancel", release);
knob.addEventListener("keydown", (event) => {
  const step = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[event.key];
  if (event.key === "Home") tune(0);
  else if (event.key === "End") tune(STATIONS.length - 1);
  else if (step) tune(current + step);
  else return;
  event.preventDefault();
});
let wheelAt = 0;
knob.addEventListener("wheel", (event) => {
  event.preventDefault();
  if (performance.now() - wheelAt < 250) return;
  wheelAt = performance.now();
  tune(current + (event.deltaY > 0 ? 1 : -1));
}, { passive: false });

// ---- Start -----------------------------------------------------------------------
new ResizeObserver(() => { fit(); }).observe(screen);
new ResizeObserver(() => drawScale()).observe(dial);
fit();
const start = STATIONS.findIndex((station) => "#" + station.scene === location.hash);
current = -1;
tune(Math.max(0, start));
