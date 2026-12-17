// Loom landing: weaves the header, scene swatches and section marks from weave drafts,
// and drives the embedded SlopWorld client (../../app/demo.html, scripted in web/src/demo).

// ---- Weave structures -----------------------------------------------------------
// Each returns true where the warp (vertical thread) lies on top at column i, row j.
const mod = (n, m) => ((n % m) + m) % m;
const fold = (n, m) => {
  const k = mod(n, 2 * m);
  return k < m ? k : 2 * m - 1 - k;
};
const WEAVES = {
  plain: (i, j) => (i + j) % 2 === 0,
  twill: (i, j) => mod(i + j, 4) < 2,
  basket: (i, j) => (Math.floor(i / 2) + Math.floor(j / 2)) % 2 === 0,
  herringbone: (i, j) => mod(Math.floor(i / 6) % 2 ? i - j : i + j, 4) < 2,
  diamond: (i, j) => mod(fold(i, 8) + fold(j, 8), 4) < 2,
  satin: (i, j) => mod(2 * i + j, 5) === 0,
  houndstooth: (i, j) => mod(i - j, 4) < 2,
};

// ---- Thread colours (SlopWorld Moss) ---------------------------------------------
// A quiet ground with sparse accents, so the structure reads before the colour does.
const warpColour = (i) => (mod(i, 24) === 11 ? "#6b9f8c" : mod(i, 12) === 5 ? "#97993f" : mod(i, 2) ? "#45482a" : "#4d5030");
const weftColour = (j) => {
  const k = mod(j, 16);
  if (k === 6 || k === 7) return "#c2a84a";
  if (k === 14 || k === 15) return "#2f3122";
  return mod(j, 2) ? "#7a7258" : "#847b5f";
};
// Houndstooth needs its four-and-four colour order in both directions.
const TOOTH = (n) => (mod(n, 8) < 4 ? "#26281d" : "#b3aa8c");
function colours(name) {
  if (name === "houndstooth") return { warp: TOOTH, weft: TOOTH };
  return { warp: warpColour, weft: weftColour };
}

const SCENES = [
  { id: "hero", tab: "Terminals", weave: "twill", structure: "Twill 2/2",
    caption: "The lead agent takes a card and hands the review to a worker, while the tests keep running in the pane below." },
  { id: "board", tab: "Board", weave: "basket", structure: "Basket 2×2",
    caption: "Cards move across the board as their agents report." },
  { id: "card", tab: "Task card", weave: "diamond", structure: "Diamond twill",
    caption: "One task opened: its checklist, links, comments and history." },
  { id: "git", tab: "Changes", weave: "herringbone", structure: "Herringbone",
    caption: "A diff read, staged and committed, until the tree is clean again." },
  { id: "preview", tab: "Sandbox", weave: "satin", structure: "Satin, 5-end",
    caption: "An agent's sandbox settings, walked through to the launch preview of its mounts and network." },
  { id: "library", tab: "Library", weave: "houndstooth", structure: "Houndstooth",
    caption: "Saved prompts and commands run from the sidebar; a short errand agent arrives and leaves." },
];

// ---- Drawing --------------------------------------------------------------------
// One cell: the top thread as a rounded strip, shaded across its width, darkened where it
// dives under its neighbour.
function cell(ctx, x, y, c, up, colour, lift) {
  const g = Math.max(1, c * 0.14);
  ctx.fillStyle = colour;
  if (up) {
    ctx.fillRect(x + g, y, c - 2 * g, c);
    ctx.fillStyle = "rgba(0,0,0,.28)";
    ctx.fillRect(x + g, y, (c - 2 * g) * 0.22, c);
    ctx.fillRect(x + c - g - (c - 2 * g) * 0.22, y, (c - 2 * g) * 0.22, c);
    ctx.fillRect(x + g, y, c - 2 * g, g * 0.8);
    ctx.fillRect(x + g, y + c - g * 0.8, c - 2 * g, g * 0.8);
    ctx.fillStyle = "rgba(255,250,225,.16)";
    ctx.fillRect(x + c * 0.42, y + g, c * 0.16, c - 2 * g);
  } else {
    ctx.fillRect(x, y + g, c, c - 2 * g);
    ctx.fillStyle = "rgba(0,0,0,.28)";
    ctx.fillRect(x, y + g, c, (c - 2 * g) * 0.22);
    ctx.fillRect(x, y + c - g - (c - 2 * g) * 0.22, c, (c - 2 * g) * 0.22);
    ctx.fillRect(x, y + g, g * 0.8, c - 2 * g);
    ctx.fillRect(x + c - g * 0.8, y + g, g * 0.8, c - 2 * g);
    ctx.fillStyle = "rgba(255,250,225,.16)";
    ctx.fillRect(x + g, y + c * 0.42, c - 2 * g, c * 0.16);
  }
  if (lift) {
    ctx.fillStyle = "rgba(240,232,200,.2)";
    if (up) ctx.fillRect(x + g, y, c - 2 * g, c);
    else ctx.fillRect(x, y + g, c, c - 2 * g);
  }
}

function sized(canvas) {
  const dpr = Math.min(2, devicePixelRatio || 1);
  const w = canvas.clientWidth;
  const h = canvas.clientHeight;
  canvas.width = Math.round(w * dpr);
  canvas.height = Math.round(h * dpr);
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  return { ctx, w, h };
}

function swatch(canvas, name, c = 7) {
  const { ctx, w, h } = sized(canvas);
  ctx.fillStyle = "#16170e";
  ctx.fillRect(0, 0, w, h);
  const weave = WEAVES[name];
  const { warp, weft } = colours(name);
  for (let j = 0; j * c < h; j++) {
    for (let i = 0; i * c < w; i++) {
      const up = weave(i, j);
      cell(ctx, i * c, j * c, c, up, up ? warp(i) : weft(j), false);
    }
  }
}

// ---- The header cloth -----------------------------------------------------------
const cloth = document.getElementById("weave");
let pattern = "twill";
let previous = "twill";
let woven = Infinity; // rows of the new pattern woven so far
let pointer = null;
let geometry = null;

function layout() {
  const c = innerWidth < 700 ? 9 : 12;
  const { ctx, w, h } = sized(cloth);
  const fringe = Math.min(64, h * 0.24);
  const rows = Math.floor((h - fringe) / c);
  geometry = { ctx, w, h, c, rows, cols: Math.ceil(w / c), band: rows * c };
}

function paint() {
  const { ctx, w, h, c, rows, cols, band } = geometry;
  ctx.clearRect(0, 0, w, h);
  ctx.fillStyle = "#16170e";
  ctx.fillRect(0, 0, w, band);
  const shuttle = Math.floor(woven);
  for (let j = 0; j < rows; j++) {
    const name = j < shuttle ? pattern : previous;
    const weave = WEAVES[name];
    const { warp, weft } = colours(name);
    for (let i = 0; i < cols; i++) {
      const up = weave(i, j);
      const lift = pointer && (up ? i === pointer.i : j === pointer.j);
      cell(ctx, i * c, j * c, c, up, up ? warp(i) : weft(j), lift);
    }
  }
  // The shuttle's pass: a bright weft line at the row being woven.
  if (shuttle < rows) {
    ctx.fillStyle = "rgba(195,198,90,.75)";
    ctx.fillRect(0, shuttle * c + c * 0.4, w, c * 0.2);
  }
  // Loose warp ends hanging below the cloth, each cut to its own length.
  const { warp } = colours(pattern);
  for (let i = 0; i < cols; i++) {
    const length = 10 + ((Math.sin(i * 12.9898) * 43758.5453) % 1 + 1) % 1 * (h - band - 12);
    const sway = Math.sin(i * 0.7) * 2;
    const grad = ctx.createLinearGradient(0, band, 0, band + length);
    grad.addColorStop(0, warp(i));
    grad.addColorStop(1, "rgba(22,23,14,0)");
    ctx.strokeStyle = grad;
    ctx.lineWidth = c * 0.5;
    ctx.beginPath();
    ctx.moveTo(i * c + c / 2, band);
    ctx.quadraticCurveTo(i * c + c / 2, band + length * 0.6, i * c + c / 2 + sway, band + length);
    ctx.stroke();
  }
}

function reweave(name) {
  if (name === pattern) return;
  previous = pattern;
  pattern = name;
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
    woven = Infinity;
    paint();
    return;
  }
  woven = 0;
  const start = performance.now();
  const rows = geometry.rows;
  const step = (now) => {
    woven = ((now - start) / 900) * rows;
    paint();
    if (woven < rows + 1) requestAnimationFrame(step);
    else woven = Infinity;
  };
  requestAnimationFrame(step);
}

cloth.parentElement.addEventListener("pointermove", (event) => {
  const box = cloth.getBoundingClientRect();
  const { c, rows } = geometry;
  const j = Math.floor((event.clientY - box.top) / c);
  pointer = j < rows ? { i: Math.floor((event.clientX - box.left) / c), j } : null;
  if (woven === Infinity) paint();
});
cloth.parentElement.addEventListener("pointerleave", () => {
  pointer = null;
  if (woven === Infinity) paint();
});

// ---- Demo client ----------------------------------------------------------------
// The client keeps a logical size and is scaled into the column; narrow columns get a
// phone-sized client with its sidebar folded.
const DESK = { w: 1280, h: 740 };
const PHONE = { w: 400, h: 700 };
const frame = document.getElementById("frame");
const iframe = document.getElementById("client");
const status = document.getElementById("status");
let current = "hero";
let size = null;

const sizeFor = () => (frame.clientWidth < 620 ? PHONE : DESK);
const url = (scene, phone) => `../../app/demo.html?scene=${scene}${phone && scene !== "library" ? "&sidebar=0" : ""}`;
function fit() {
  const scale = frame.clientWidth / size.w;
  Object.assign(iframe.style, { width: `${size.w}px`, height: `${size.h}px`, transform: `scale(${scale})` });
  frame.style.height = `${size.h * scale}px`;
}
function load() {
  size = sizeFor();
  fit();
  iframe.contentWindow.location.replace(url(current, size === PHONE));
  drive(false);
}
function drive(on) {
  frame.classList.toggle("driven", on);
  status.classList.toggle("on", on);
  status.querySelector("span").textContent = on ? "You hold the shuttle. Rethread to hand it back." : "Weaving a scripted sample";
}
document.getElementById("take").addEventListener("click", () => {
  drive(true);
  // The client stops steering its own panes (web/src/demo/scenes.ts).
  iframe.contentWindow.postMessage("slop-demo-drive", location.origin);
  iframe.focus();
});
document.getElementById("replay").addEventListener("click", load);
new ResizeObserver(() => {
  if (!size) return;
  if (sizeFor() !== size) load();
  else fit();
}).observe(frame);

const treadles = document.querySelector(".treadles");
const tabs = SCENES.map((scene, n) => {
  const button = document.createElement("button");
  button.type = "button";
  button.role = "tab";
  button.dataset.scene = scene.id;
  button.setAttribute("aria-controls", "frame");
  button.innerHTML = `<canvas aria-hidden="true"></canvas><span><b>${scene.tab}</b><small>${scene.structure}</small></span>`;
  button.addEventListener("click", () => select(scene.id));
  button.addEventListener("keydown", (event) => {
    const move = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    if (!move) return;
    const next = SCENES[(n + move + SCENES.length) % SCENES.length];
    select(next.id);
    tabs[SCENES.indexOf(next)].focus();
  });
  treadles.append(button);
  return button;
});

function select(id) {
  current = id;
  const scene = SCENES.find((each) => each.id === id);
  for (const tab of tabs) {
    const on = tab.dataset.scene === id;
    tab.setAttribute("aria-selected", on);
    tab.tabIndex = on ? 0 : -1;
  }
  document.getElementById("structure").textContent = scene.structure;
  document.getElementById("structure-scene").textContent = scene.tab;
  document.getElementById("caption").textContent = scene.caption;
  document.getElementById("full").href = url(id, false);
  reweave(scene.weave);
  load();
}

function drawAll() {
  layout();
  paint();
  for (const [n, tab] of tabs.entries()) swatch(tab.querySelector("canvas"), SCENES[n].weave, 6);
  for (const canvas of document.querySelectorAll("canvas[data-weave]")) swatch(canvas, canvas.dataset.weave, 10);
  swatch(document.getElementById("hem"), "twill", 8);
}
let resizing = 0;
addEventListener("resize", () => {
  cancelAnimationFrame(resizing);
  resizing = requestAnimationFrame(drawAll);
});
drawAll();
select("hero");
