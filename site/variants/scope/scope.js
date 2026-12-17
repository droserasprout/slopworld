// Scope landing: an oscilloscope whose input channels are the demo client's scenes.
// Picking a channel morphs the trace and puts that scene in the probe frame (the real
// client replaying sample data). A visitor's clicks inside the frame show on the trace.

const TAU = Math.PI * 2;
const frac = (v) => v - Math.floor(v);
// Each waveform takes x in [0, 1) across the screen and t in seconds; returns -1..1.
const CHANNELS = [
  {
    scene: "hero", name: "Terminals", color: "#c3c65a", scale: "200 mV/div", time: "M 50 ms",
    text: "A lead agent fixes a bug and asks a worker to review it, while tests rerun underneath.",
    measure: [["Agents", "5"], ["Working", "2"], ["Down", "1"], ["Shells", "2"]],
    wave: (x, t) => 0.42 * Math.sin(TAU * (3 * x - 0.6 * t)) + 0.17 * Math.sin(TAU * (11 * x - 1.7 * t)) + 0.07 * Math.sin(TAU * (29 * x + 3 * t)),
  },
  {
    scene: "board", name: "Board", color: "#8abfaa", scale: "500 mV/div", time: "M 1 s",
    text: "Cards move from Todo to Done by themselves as agents report progress.",
    measure: [["Columns", "4"], ["Cards", "8"], ["Project", "slopworld"], ["Updates", "live"]],
    wave: (x, t) => {
      // Cards climb column by column, then the board starts over.
      const p = frac(x * 2 + t * 0.12) * 4;
      const step = Math.floor(p);
      const rise = Math.min(1, (p - step) * 12);
      const level = step === 0 ? 3 - 3 * rise : step - 1 + rise;
      return -0.6 + level * 0.4;
    },
  },
  {
    scene: "card", name: "Task", color: "#dcc465", scale: "1 V/div", time: "M 200 ms",
    text: "One card holds the checklist, the discussion, a screenshot and the linked worktree.",
    measure: [["Card", "SW-42"], ["Checklist", "1/4"], ["Comments", "3"], ["Owner", "lead"]],
    wave: (x, t) => {
      // A tick of the checklist: a short pulse with a soft fall.
      const p = frac(x * 5 - t * 0.35);
      return p < 0.26 ? 0.55 : p < 0.31 ? 0.55 - ((p - 0.26) / 0.05) * 1.1 : -0.55;
    },
  },
  {
    scene: "git", name: "Changes", color: "#a3bf70", scale: "500 mV/div", time: "M 20 ms",
    text: "Read the patch, stage the files you trust, then move on to the next one.",
    measure: [["Files", "3"], ["Added", "+45"], ["Removed", "−11"], ["Branch", "main"]],
    wave: (x, t) => {
      const p = frac(x * 4 - t * 0.25);
      const n = Math.floor(x * 4 - t * 0.25);
      return (n % 2 ? -1 : 1) * (0.62 - p * 0.95) * (n % 3 === 0 ? 0.7 : 1);
    },
  },
  {
    scene: "preview", name: "Sandbox", color: "#85afc7", scale: "200 mV/div", time: "M 100 ms",
    text: "Before an agent launches, see what it may read, write and reach over the network.",
    measure: [["Hidden", "2 dirs"], ["Read-only", "4"], ["Network", "per agent"], ["VM", "none"]],
    clip: 0.4,
    wave: (x, t) => Math.max(-0.4, Math.min(0.4, 0.75 * Math.sin(TAU * (2.5 * x - 0.4 * t)))),
  },
  {
    scene: "library", name: "Library", color: "#bc96b8", scale: "200 mV/div", time: "M 500 ms",
    text: "Saved prompts and shell commands, one click away in the sidebar.",
    measure: [["Saved", "5"], ["Prompts", "2"], ["Commands", "3"], ["Errand", "1 agent"]],
    wave: (x, t) => {
      const p = frac(x * 2.5 - t * 0.2);
      const envelope = p < 0.45 ? Math.sin((p / 0.45) * Math.PI) : 0;
      return envelope * 0.62 * Math.sin(TAU * 26 * x);
    },
  },
];
const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
const $ = (selector) => document.querySelector(selector);
const crt = $("#crt");
const grid = $("#grid");
const trace = $("#trace");
const screen = $("#screen");
const frame = $("#client");
const list = $("#channels");
let current = -1;
let previous = 0;
let morphAt = -1e9;
let driving = false;
let kick = 0;

// ---- Channel pickers ----------------------------------------------------------------
function glyph(wave) {
  let d = "";
  for (let i = 0; i <= 60; i++) d += `${i ? "L" : "M"}${i} ${(12 - wave(i / 60, 0) * 10).toFixed(1)}`;
  return `<svg viewBox="0 0 60 24" aria-hidden="true"><path d="M0 12H60" class="axis"/><path d="${d}"/></svg>`;
}
CHANNELS.forEach((channel, i) => {
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("role", "radio");
  button.style.setProperty("--c", channel.color);
  button.innerHTML = `<span class="ch">CH${i + 1}</span>${glyph(channel.wave)}<b>${channel.name}</b><small>${channel.text}</small>`;
  button.onclick = () => pick(i);
  list.append(button);
});
list.addEventListener("keydown", (event) => {
  const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
  if (!step) return;
  event.preventDefault();
  pick((current + step + CHANNELS.length) % CHANNELS.length);
  list.children[current].focus();
});
addEventListener("keydown", (event) => {
  if (event.target.closest?.("input, textarea, select") || event.metaKey || event.ctrlKey || event.altKey) return;
  const n = Number(event.key);
  if (n >= 1 && n <= CHANNELS.length) pick(n - 1);
});

function pick(index, { scroll = true } = {}) {
  if (index === current) return;
  previous = current < 0 ? index : current;
  current = index;
  morphAt = performance.now();
  const channel = CHANNELS[index];
  [...list.children].forEach((button, i) => {
    button.setAttribute("aria-checked", i === index);
    button.tabIndex = i === index ? 0 : -1;
  });
  document.documentElement.style.setProperty("--trace", channel.color);
  $("#hudCh").textContent = `CH${index + 1} ${channel.name.toUpperCase()}`;
  $("#hudScale").textContent = channel.scale;
  $("#hudTime").textContent = channel.time;
  $("#measure").innerHTML = channel.measure.map(([k, v]) => `<div><dt>${k}</dt><dd>${v}</dd></div>`).join("");
  $("#note").textContent = channel.text;
  history.replaceState(null, "", "#" + channel.scene);
  load();
  if (scroll && narrow()) screen.scrollIntoView({ block: "nearest", behavior: reduced ? "auto" : "smooth" });
  if (reduced) draw(performance.now());
}

// ---- Probe frame ------------------------------------------------------------------------
const narrow = () => screen.clientWidth < 640;
function fit() {
  const width = screen.clientWidth;
  const logical = narrow() ? Math.max(360, width / 0.92) : Math.max(1200, width);
  const ratio = width / logical;
  frame.style.width = `${logical}px`;
  frame.style.height = `${screen.clientHeight / ratio}px`;
  frame.style.transform = `scale(${ratio})`;
}
function load() {
  const { scene } = CHANNELS[current];
  const url = new URL("../../app/demo.html", location.href);
  url.searchParams.set("scene", scene);
  if (narrow() && scene !== "library") url.searchParams.set("sidebar", "0");
  $("#probeURL").textContent = `app/demo.html?scene=${scene}`;
  $("#expand").href = new URL(`../../app/demo.html?scene=${scene}`, location.href).href;
  setDriving(false);
  frame.contentWindow.location.replace(url.href);
}
frame.addEventListener("load", () => {
  // The client hands itself over at a visitor's first click or key (web/src/demo/scenes.ts).
  const win = frame.contentWindow;
  for (const type of ["pointerdown", "keydown"]) {
    win.addEventListener(type, (event) => {
      if (!event.isTrusted) return;
      setDriving(true);
      kick = 1;
    }, { capture: true });
  }
});
function setDriving(on) {
  driving = on;
  document.body.classList.toggle("manual", on);
  $("#state").textContent = on ? "Manual · you have control" : "Auto · replaying sample data";
  $("#hudTrig").textContent = on ? "TRIG ↑ NORMAL · your input" : "TRIG ↑ AUTO";
  $("#take").hidden = on;
}
$("#take").onclick = () => {
  frame.contentWindow.postMessage("slop-demo-drive", location.origin);
  setDriving(true);
  frame.focus();
};
$("#replay").onclick = load;

// ---- Display ------------------------------------------------------------------------------
const DIV_X = 10;
const DIV_Y = 8;
let W = 0;
let H = 0;
let dpr = 1;
function size() {
  dpr = Math.min(2, devicePixelRatio || 1);
  W = crt.clientWidth;
  H = crt.clientHeight;
  for (const canvas of [grid, trace]) {
    canvas.width = Math.round(W * dpr);
    canvas.height = Math.round(H * dpr);
  }
  drawGrid();
}
function drawGrid() {
  const g = grid.getContext("2d");
  g.setTransform(dpr, 0, 0, dpr, 0, 0);
  g.clearRect(0, 0, W, H);
  g.strokeStyle = "rgba(240,232,200,0.07)";
  g.lineWidth = 1;
  g.beginPath();
  for (let i = 1; i < DIV_X; i++) {
    const x = Math.round((i * W) / DIV_X) + 0.5;
    g.moveTo(x, 0);
    g.lineTo(x, H);
  }
  for (let i = 1; i < DIV_Y; i++) {
    const y = Math.round((i * H) / DIV_Y) + 0.5;
    g.moveTo(0, y);
    g.lineTo(W, y);
  }
  g.stroke();
  // Centre axes with fifth-division ticks.
  g.strokeStyle = "rgba(240,232,200,0.2)";
  g.beginPath();
  const cx = Math.round(W / 2) + 0.5;
  const cy = Math.round(H / 2) + 0.5;
  g.moveTo(0, cy);
  g.lineTo(W, cy);
  g.moveTo(cx, 0);
  g.lineTo(cx, H);
  for (let i = 0; i <= DIV_X * 5; i++) {
    const x = Math.round((i * W) / (DIV_X * 5)) + 0.5;
    g.moveTo(x, cy - 3);
    g.lineTo(x, cy + 3);
  }
  for (let i = 0; i <= DIV_Y * 5; i++) {
    const y = Math.round((i * H) / (DIV_Y * 5)) + 0.5;
    g.moveTo(cx - 3, y);
    g.lineTo(cx + 3, y);
  }
  g.stroke();
}

const ease = (v) => (v < 0 ? 0 : v > 1 ? 1 : v * v * (3 - 2 * v));
function sample(x, t, now) {
  const mix = ease((now - morphAt) / 650);
  const a = CHANNELS[previous].wave(x, t);
  const b = CHANNELS[current].wave(x, t);
  let y = a + (b - a) * mix;
  // A visitor's click shows as a decaying burst riding on the trace.
  if (kick > 0.01) y += kick * 0.5 * Math.exp(-((x - 0.5) ** 2) / 0.004) * Math.sin(TAU * 18 * x + t * 20);
  return y;
}
function draw(now) {
  const t = reduced ? 0 : now / 1000;
  const c = trace.getContext("2d");
  c.setTransform(dpr, 0, 0, dpr, 0, 0);
  // Phosphor persistence: fade the last frame instead of clearing it.
  c.globalCompositeOperation = "destination-out";
  c.fillStyle = reduced ? "rgba(0,0,0,1)" : "rgba(0,0,0,0.38)";
  c.fillRect(0, 0, W, H);
  c.globalCompositeOperation = "source-over";
  const color = CHANNELS[current].color;
  const clip = CHANNELS[current].clip;
  if (clip && now - morphAt > 400) {
    c.setLineDash([4, 5]);
    c.strokeStyle = "rgba(234,111,127,0.55)";
    c.lineWidth = 1;
    c.beginPath();
    for (const v of [clip, -clip]) {
      const y = H / 2 - v * (H / 2) * 0.92 - 0.5;
      c.moveTo(0, y);
      c.lineTo(W, y);
    }
    c.stroke();
    c.setLineDash([]);
  }
  c.strokeStyle = color;
  c.lineWidth = 1.8;
  c.shadowColor = color;
  c.shadowBlur = 9;
  c.beginPath();
  const steps = Math.max(200, Math.round(W / 2));
  for (let i = 0; i <= steps; i++) {
    const x = i / steps;
    const y = H / 2 - sample(x, t, now) * (H / 2) * 0.92;
    if (i) c.lineTo(x * W, y);
    else c.moveTo(0, y);
  }
  c.stroke();
  c.shadowBlur = 0;
  // Trigger level marker on the right edge.
  c.fillStyle = color;
  c.beginPath();
  c.moveTo(W, H / 2 - 6);
  c.lineTo(W - 8, H / 2);
  c.lineTo(W, H / 2 + 6);
  c.fill();
  kick *= 0.94;
}
let last = 0;
function loop(now) {
  if (now - last > 30 && !document.hidden) {
    last = now;
    draw(now);
  }
  requestAnimationFrame(loop);
}

// Cursor: a vertical marker with a time and level readout.
const cursor = $("#cursor");
const readout = $("#cursorRead");
crt.addEventListener("pointermove", (event) => {
  const box = crt.getBoundingClientRect();
  const x = (event.clientX - box.left) / box.width;
  const v = sample(x, reduced ? 0 : performance.now() / 1000, performance.now());
  const perDiv = parseFloat(CHANNELS[current].scale) * (CHANNELS[current].scale.includes("mV") ? 1 : 1000);
  const time = parseFloat(CHANNELS[current].time.slice(2)) * (CHANNELS[current].time.endsWith(" s") ? 1000 : 1);
  cursor.style.transform = `translateX(${event.clientX - box.left}px)`;
  crt.classList.add("measuring");
  readout.textContent = `Δt ${((x - 0.5) * DIV_X * time).toFixed(1)} ms   v ${((v * DIV_Y * perDiv) / 2 / 0.92 / 1000).toFixed(3)} V`;
});
crt.addEventListener("pointerleave", () => crt.classList.remove("measuring"));

// ---- Start ----------------------------------------------------------------------------------
new ResizeObserver(() => { size(); if (reduced && current >= 0) draw(performance.now()); }).observe(crt);
new ResizeObserver(fit).observe(screen);
size();
fit();
const fromHash = CHANNELS.findIndex((channel) => "#" + channel.scene === location.hash);
pick(Math.max(0, fromHash), { scroll: false });
if (!reduced) requestAnimationFrame(loop);
