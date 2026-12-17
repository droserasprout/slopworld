// Delta landing: draws a topographic river delta whose distributaries pick the demo scene,
// and drives the embedded SlopWorld client (../../app/demo.html, scripted in web/src/demo).

const SVG = "http://www.w3.org/2000/svg";
const W = 1440;
const H = 780;

// ---- Scenes ---------------------------------------------------------------------
// West to east along the coast. `reach` is the name lettered along the channel.
const SCENES = [
  { id: "hero", tab: "Terminals", reach: "Session Reach", task: "Delegate a review",
    caption: "A lead agent hands a review to a worker while the tests run in the next pane." },
  { id: "board", tab: "Board", reach: "Board Channel", task: "Follow the cards",
    caption: "Cards move across the board as their agents report progress." },
  { id: "card", tab: "Task card", reach: "Card Creek", task: "Read one task",
    caption: "A task's card: its checklist, linked worktree, comments and history." },
  { id: "git", tab: "Changes", reach: "Diff Run", task: "Stage the patch",
    caption: "Read a diff, stage it and commit. The tree comes back clean." },
  { id: "preview", tab: "Sandbox", reach: "Sandbox Levee", task: "Fence an agent",
    caption: "An agent's settings, from its sandbox to the launch preview of mounts and network." },
  { id: "library", tab: "Library", reach: "Library Inlet", task: "Run a saved prompt",
    caption: "Saved prompts and commands, and a short errand agent that comes and goes." },
];

// ---- Channel geometry -----------------------------------------------------------
// Control points; shared arms are repeated so each branch is one path from the fork.
const trunk = [[1010, -30], [990, 50], [1042, 140], [1000, 232], [960, 330]];
const west = [[960, 330], [900, 380], [842, 420], [790, 470]];
const east = [[960, 330], [1030, 386], [1090, 426], [1150, 470]];
const ends = [
  [...west, [720, 500], [650, 560], [612, 640], [622, 712], [600, 806]],
  [...west, [762, 540], [722, 612], [760, 684], [750, 806]],
  [...west, [832, 540], [882, 602], [868, 684], [900, 806]],
  [...east, [1102, 532], [1062, 602], [1072, 690], [1050, 806]],
  [...east, [1192, 540], [1232, 612], [1192, 692], [1200, 806]],
  [...east, [1242, 500], [1312, 562], [1332, 652], [1350, 806]],
];
const creeks = [
  [[1300, -20], [1200, 60], [1100, 122], [1042, 140]],
  [[1440, 262], [1340, 302], [1240, 382], [1150, 470]],
  [[560, -20], [700, 82], [850, 180], [1000, 232]],
  [[0, 520], [150, 540], [320, 572], [480, 612], [612, 640]],
];

// Catmull-Rom through the points, sampled densely.
function smooth(points, step = 6) {
  const out = [];
  for (let i = 0; i < points.length - 1; i++) {
    const p0 = points[Math.max(0, i - 1)];
    const p1 = points[i];
    const p2 = points[i + 1];
    const p3 = points[Math.min(points.length - 1, i + 2)];
    const n = Math.max(2, Math.ceil(Math.hypot(p2[0] - p1[0], p2[1] - p1[1]) / step));
    for (let k = 0; k < n; k++) {
      const t = k / n;
      const t2 = t * t;
      const t3 = t2 * t;
      const f = (a, b, c, d) =>
        0.5 * (2 * b + (-a + c) * t + (2 * a - 5 * b + 4 * c - d) * t2 + (-a + 3 * b - 3 * c + d) * t3);
      out.push([f(p0[0], p1[0], p2[0], p3[0]), f(p0[1], p1[1], p2[1], p3[1])]);
    }
  }
  out.push(points[points.length - 1]);
  return out;
}
const pathOf = (pts) => "M" + pts.map(([x, y]) => `${x.toFixed(1)} ${y.toFixed(1)}`).join("L");

// ---- Terrain --------------------------------------------------------------------
function hash(x, y) {
  let h = (x * 374761393 + y * 668265263) ^ 0x5bd1e995;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967295;
}
function noise(x, y) {
  const xi = Math.floor(x);
  const yi = Math.floor(y);
  const xf = x - xi;
  const yf = y - yi;
  const u = xf * xf * (3 - 2 * xf);
  const v = yf * yf * (3 - 2 * yf);
  const a = hash(xi, yi);
  const b = hash(xi + 1, yi);
  const c = hash(xi, yi + 1);
  const d = hash(xi + 1, yi + 1);
  return a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v;
}
function fbm(x, y) {
  let sum = 0;
  let amp = 0.55;
  let f = 1 / 210;
  for (let o = 0; o < 4; o++) {
    sum += amp * noise(x * f + o * 17, y * f - o * 11);
    amp *= 0.5;
    f *= 2.1;
  }
  return sum;
}

function drawMap() {
  const svg = document.getElementById("map");
  const el = (name, attrs, parent) => {
    const node = document.createElementNS(SVG, name);
    for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
    parent?.append(node);
    return node;
  };

  const trunkPts = smooth(trunk);
  const branchPts = ends.map((points) => smooth(points));
  const creekPts = creeks.map((points) => smooth(points));
  // Water pulls the land down around it: the wider the channel, the wider the valley.
  const water = [
    ...trunkPts.map((p) => [...p, 1.2]),
    ...branchPts.flat().map((p) => [...p, 1]),
    ...creekPts.flat().map((p) => [...p, 0.55]),
  ].filter((_, i) => i % 2 === 0);

  const step = 10;
  const cols = W / step + 1;
  const rows = H / step + 1;
  const field = new Float32Array(cols * rows);
  for (let j = 0; j < rows; j++) {
    for (let i = 0; i < cols; i++) {
      const x = i * step;
      const y = j * step;
      let near = 0;
      for (const [wx, wy, weight] of water) {
        const d2 = (x - wx) ** 2 + (y - wy) ** 2;
        if (d2 < 40000) near = Math.max(near, weight * Math.exp(-d2 / 3600) + 0.4 * weight * Math.exp(-d2 / 22000));
      }
      const slope = Math.pow(1 - y / H, 1.15);
      const highland = 0.16 * Math.exp(-((x - 300) ** 2 + (y - 160) ** 2) / 90000);
      const ridge = 0.12 * Math.exp(-((x - 1250) ** 2 + (y - 120) ** 2) / 50000);
      field[j * cols + i] = 0.78 * slope + 0.24 * fbm(x, y) + highland + ridge - 0.2 * near;
    }
  }

  // Marching squares, one path per level.
  const contours = svg.querySelector("#contours");
  const low = [107, 159, 140];
  const high = [151, 153, 63];
  const levels = 30;
  for (let l = 1; l < levels; l++) {
    const level = -0.05 + l * 0.04;
    let d = "";
    for (let j = 0; j < rows - 1; j++) {
      for (let i = 0; i < cols - 1; i++) {
        const a = field[j * cols + i];
        const b = field[j * cols + i + 1];
        const c = field[(j + 1) * cols + i + 1];
        const e = field[(j + 1) * cols + i];
        const code = (a > level ? 8 : 0) | (b > level ? 4 : 0) | (c > level ? 2 : 0) | (e > level ? 1 : 0);
        if (code === 0 || code === 15) continue;
        const x = i * step;
        const y = j * step;
        const lerp = (p, q) => (level - p) / (q - p);
        const top = [x + step * lerp(a, b), y];
        const right = [x + step, y + step * lerp(b, c)];
        const bottom = [x + step * lerp(e, c), y + step];
        const left = [x, y + step * lerp(a, e)];
        const seg = (p, q) => (d += `M${p[0].toFixed(1)} ${p[1].toFixed(1)}L${q[0].toFixed(1)} ${q[1].toFixed(1)}`);
        switch (code) {
          case 1: case 14: seg(left, bottom); break;
          case 2: case 13: seg(bottom, right); break;
          case 3: case 12: seg(left, right); break;
          case 4: case 11: seg(top, right); break;
          case 6: case 9: seg(top, bottom); break;
          case 7: case 8: seg(left, top); break;
          case 5: seg(left, top); seg(bottom, right); break;
          case 10: seg(top, right); seg(left, bottom); break;
        }
      }
    }
    const t = l / levels;
    const rgb = low.map((v, k) => Math.round(v + (high[k] - v) * t)).join(",");
    const index = l % 5 === 0;
    el("path", {
      d,
      stroke: `rgb(${rgb})`,
      "stroke-opacity": index ? 0.62 : 0.3,
      "stroke-width": index ? 1.3 : 0.75,
      class: index ? "index" : "",
    }, contours);
  }

  // Spot heights and survey crosses.
  const heights = svg.querySelector("#heights");
  const spots = [[180, 84], [460, 300], [1150, 86], [1360, 330], [700, 220], [1260, 430], [300, 640], [860, 300]];
  for (const [x, y] of spots) {
    const v = field[Math.round(y / step) * cols + Math.round(x / step)];
    const g = el("g", { transform: `translate(${x} ${y})` }, heights);
    el("path", { d: "M-3 0H3M0 -3V3" }, g);
    el("text", { x: 6, y: 4 }, g).textContent = String(Math.round(v * 480));
  }
  for (let x = 240; x < W; x += 240) for (let y = 180; y < H - 80; y += 180) {
    el("path", { d: `M${x - 6} ${y}H${x + 6}M${x} ${y - 6}V${y + 6}`, class: "graticule" }, heights);
  }

  // Channels: creeks and trunk first, then the six distributaries on top.
  const channels = svg.querySelector("#channels");
  for (const pts of creekPts) {
    el("path", { d: pathOf(pts), class: "creek" }, channels);
  }
  el("path", { d: pathOf(trunkPts), class: "bank trunk" }, channels);
  el("path", { d: pathOf(trunkPts), class: "water trunk" }, channels);
  el("text", { class: "reach big" }, channels).innerHTML =
    `<textPath href="#trunk-line" startOffset="18%">SlopWorld · main</textPath>`;
  el("path", { d: pathOf(trunkPts), id: "trunk-line", fill: "none", stroke: "none" }, channels);

  const mouths = svg.querySelector("#mouths");
  // Every bank goes down before any water, so shared arms never show a seam.
  for (const pts of branchPts) el("path", { d: pathOf(pts), class: "bank" }, channels);
  el("path", { d: pathOf(trunkPts), class: "water trunk" }, channels);
  return SCENES.map((scene, n) => {
    const pts = branchPts[n];
    const g = el("g", { class: "branch", "data-scene": scene.id }, channels);
    el("path", { d: pathOf(pts), class: "water", id: `reach-${scene.id}` }, g);
    el("path", { d: pathOf(pts), class: "flow" }, g);
    // Letter the reach name along its lower half, where the branch has its own water.
    el("text", { class: "reach" }, g).innerHTML =
      `<textPath href="#reach-${scene.id}" startOffset="58%">${scene.reach}</textPath>`;
    el("path", { d: pathOf(pts), class: "hit" }, g);

    const [mx] = ends[n][ends[n].length - 1];
    const m = el("g", { class: "mouth", "data-scene": scene.id, transform: `translate(${mx} ${H - 46})` }, mouths);
    el("rect", { x: -64, y: -14, width: 128, height: 28, rx: 14 }, m);
    el("text", { y: 5 }, m).textContent = `${String(n + 1).padStart(2, "0")}  ${scene.tab}`;
    for (const target of [g, m]) {
      target.addEventListener("click", () => {
        select(scene.id);
        document.getElementById("estuary").scrollIntoView({ behavior: "smooth", block: "start" });
      });
    }
    return [g, m];
  }).flat();
}

// ---- Demo client ----------------------------------------------------------------
// The frame keeps the client at a logical size and scales it down to the column. Narrow
// columns get a phone-sized client with its sidebar folded, so text stays readable.
const DESK = { w: 1280, h: 760 };
const PHONE = { w: 400, h: 700 };
const frameBox = document.getElementById("frame");
const iframe = document.getElementById("client");
const take = document.getElementById("take");
const state = document.getElementById("state");
let current = "hero";
let size = null;

function geometry() {
  return frameBox.clientWidth < 620 ? PHONE : DESK;
}
function url(scene, phone) {
  return `../../app/demo.html?scene=${scene}${phone && scene !== "library" ? "&sidebar=0" : ""}`;
}
function load() {
  size = geometry();
  fit();
  iframe.contentWindow.location.replace(url(current, size === PHONE));
  driving(false);
}
function fit() {
  const scale = frameBox.clientWidth / size.w;
  iframe.style.width = `${size.w}px`;
  iframe.style.height = `${size.h}px`;
  iframe.style.transform = `scale(${scale})`;
  frameBox.style.height = `${size.h * scale}px`;
}
function driving(on) {
  frameBox.classList.toggle("driven", on);
  state.classList.toggle("on", on);
  state.querySelector("span").textContent = on
    ? "You have the helm. Replay hands it back."
    : "Replaying a sample project";
}
take.addEventListener("click", () => {
  driving(true);
  // The client stops steering its own panes (web/src/demo/scenes.ts).
  iframe.contentWindow.postMessage("slop-demo-drive", location.origin);
  iframe.focus();
});
document.getElementById("replay").addEventListener("click", load);
new ResizeObserver(() => {
  if (!size) return;
  if (geometry() !== size) load();
  else fit();
}).observe(frameBox);

let marks = [];
const tabs = [];
function select(id) {
  current = id;
  const scene = SCENES.find((each) => each.id === id);
  for (const mark of marks) {
    mark.classList.toggle("on", mark.dataset.scene === id);
    // The chosen reach is drawn last, so its water runs over the shared arms.
    if (mark.dataset.scene === id) mark.parentNode.append(mark);
  }
  for (const tab of tabs) {
    const on = tab.dataset.scene === id;
    tab.setAttribute("aria-selected", on);
    tab.tabIndex = on ? 0 : -1;
  }
  document.getElementById("caption").textContent = scene.caption;
  document.getElementById("full").href = url(id, false);
  load();
}

const list = document.querySelector(".branches");
for (const [n, scene] of SCENES.entries()) {
  const li = document.createElement("li");
  li.innerHTML = `<button role="tab" data-scene="${scene.id}" aria-controls="frame"><small>${String(n + 1).padStart(2, "0")}</small><b>${scene.tab}</b><span>${scene.task}</span></button>`;
  const button = li.firstElementChild;
  button.addEventListener("click", () => select(scene.id));
  button.addEventListener("keydown", (event) => {
    const move = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    if (!move) return;
    const next = tabs[(n + move + tabs.length) % tabs.length];
    next.focus();
    select(next.dataset.scene);
  });
  tabs.push(button);
  list.append(li);
}

marks = drawMap();
select("hero");
