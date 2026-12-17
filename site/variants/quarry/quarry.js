// Quarry landing: engraves a lithographic mountain section whose rock layers pick the demo
// scene, and drives the embedded SlopWorld client (../../app/demo.html, scripted in web/src/demo).

const NS = "http://www.w3.org/2000/svg";
const W = 1440;
const H = 750;
const CUT = 580; // the erosion surface: mountains above, the cut face below

// ---- Strata ---------------------------------------------------------------------
// Youngest at the top. `rock` names the pattern in index.html's <defs>.
const STRATA = [
  { id: "hero", letter: "A", tab: "Terminals", rock: "sand", name: "session sandstone", base: "#2a2c1e", width: 70,
    caption: "A lead agent picks up a card and hands the review to a worker; tests keep running in the pane below." },
  { id: "board", letter: "B", tab: "Board", rock: "shale", name: "board shale", base: "#23251a", width: 52,
    caption: "The board, with cards moving across it as their agents report." },
  { id: "card", letter: "C", tab: "Task card", rock: "lime", name: "card limestone", base: "#2e3021", width: 84,
    caption: "One card opened: checklist, links, a picture, comments and history." },
  { id: "git", letter: "D", tab: "Changes", rock: "cong", name: "diff conglomerate", base: "#25271b", width: 62,
    caption: "The Git tab: read a diff, stage it, read the next, commit." },
  { id: "library", letter: "E", tab: "Library", rock: "coal", name: "library coal seam", base: "#1d1e14", width: 44,
    caption: "Saved prompts and commands, and an errand agent that comes and goes." },
  { id: "preview", letter: "F", tab: "Sandbox", rock: "granite", name: "sandbox granite", base: "#303226", width: 92,
    caption: "An agent's settings, from its sandbox to the launch preview of mounts and network." },
];

// ---- Helpers --------------------------------------------------------------------
function rng(seed) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const smoothstep = (a, b, x) => {
  const t = Math.min(1, Math.max(0, (x - a) / (b - a)));
  return t * t * (3 - 2 * t);
};
function el(name, attrs, parent) {
  const node = document.createElementNS(NS, name);
  for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
  parent?.append(node);
  return node;
}
const f1 = (n) => n.toFixed(1);

// A ridge profile by midpoint displacement, shaped by an envelope so the left stays low
// enough for the text.
function ridge({ seed, base, amp, rough, envelope, peaks }) {
  const random = rng(seed);
  const n = 256;
  const v = new Float32Array(n + 1);
  v[0] = random();
  v[n] = random();
  for (let size = n, scale = 1; size > 1; size /= 2, scale *= rough) {
    for (let i = size / 2; i < n; i += size) {
      v[i] = (v[i - size / 2] + v[i + size / 2]) / 2 + (random() - 0.5) * scale;
    }
  }
  return (x) => {
    const p = Math.min(n, Math.max(0, (x / W) * n));
    const i = Math.floor(p);
    const t = p - i;
    const noise = v[i] * (1 - t) + v[Math.min(n, i + 1)] * t;
    let lift = 0;
    for (const [px, ph, pw] of peaks) lift += ph * Math.exp(-(((x - px) / pw) ** 2));
    return base - envelope(x) * (amp * (0.3 + 0.7 * noise) + lift);
  };
}

const LAYERS = [
  { seed: 3, base: 430, amp: 150, rough: 0.56, peaks: [[1090, 150, 120], [1290, 90, 90], [820, 60, 100]],
    envelope: (x) => smoothstep(500, 980, x), ink: "#857a63", fill: "#1b1c12", step: 4.2, reach: 46, opacity: 0.6 },
  { seed: 7, base: 490, amp: 120, rough: 0.6, peaks: [[930, 110, 110], [1380, 70, 80]],
    envelope: (x) => smoothstep(560, 920, x), ink: "#a39b80", fill: "#19190f", step: 3.6, reach: 40, opacity: 0.7 },
  { seed: 11, base: 540, amp: 80, rough: 0.62, peaks: [[1180, 70, 90], [700, 30, 80]],
    envelope: (x) => 0.12 + 0.88 * smoothstep(600, 900, x), ink: "#c8bfa4", fill: "#17180f", step: 3, reach: 32, opacity: 0.75 },
  { seed: 19, base: CUT, amp: 40, rough: 0.65, peaks: [[1000, 26, 120]],
    envelope: (x) => 0.25 + 0.75 * smoothstep(560, 860, x), ink: "#d6ceb2", fill: "#16170e", step: 2.6, reach: 24, opacity: 0.85 },
];

// ---- Engraving ------------------------------------------------------------------
function engrave(svg) {
  const sky = svg.querySelector("#sky");
  const random = rng(42);
  // Sky: broken horizontal rules, thinning toward the horizon.
  let rules = "";
  for (let y = 14; y < 400; y += 5) {
    let x = -10 + random() * 40;
    while (x < W) {
      const len = 30 + random() * 160;
      if (random() > 0.18 + y / 700) rules += `M${f1(x)} ${y}h${f1(len)}`;
      x += len + 4 + random() * 30;
    }
  }
  el("path", { d: rules, class: "rules" }, sky);
  // The sun, ruled tighter than the sky around it.
  let sun = "";
  for (let y = 56; y < 136; y += 2.5) sun += `M1140 ${y}h80`;
  el("path", { d: sun, class: "sun", "clip-path": "url(#sun-clip)" }, sky);
  el("circle", { cx: 1180, cy: 96, r: 40, class: "sun-ring" }, sky);
  el("circle", { cx: 1180, cy: 96, r: 52, class: "sun-ring faint" }, sky);
  for (const [x, y, s] of [[960, 150, 1], [990, 138, 0.8], [1012, 160, 0.7]]) {
    el("path", { d: `M${x - 7 * s} ${y - 3 * s}q${4 * s} 0 ${7 * s} ${3 * s}q${3 * s}-${3 * s} ${7 * s}-${3 * s}`, class: "bird" }, sky);
  }

  const ridges = svg.querySelector("#ridges");
  const profiles = [];
  for (const [n, layer] of LAYERS.entries()) {
    const y = ridge(layer);
    profiles.push(y);
    const pts = [];
    for (let x = -4; x <= W + 4; x += 4) pts.push([x, Math.min(CUT, y(x))]);
    const outline = "M" + pts.map(([x, yy]) => `${x} ${f1(yy)}`).join("L");
    el("path", { d: `${outline}L${W + 4} ${CUT}L-4 ${CUT}Z`, fill: layer.fill }, ridges);

    // Shadow side (light from the upper left): long hatching down the right-facing slopes,
    // cross-hatched where they are steepest; the lit side gets only short ticks.
    let shade = "";
    let cross = "";
    let ticks = "";
    for (let x = 0; x < W; x += layer.step) {
      const top = y(x);
      if (top >= CUT - 1) continue;
      const slope = (y(x + 3) - y(x - 3)) / 6;
      const jitter = 0.7 + random() * 0.6;
      if (slope > 0.05) {
        const len = Math.min(layer.reach, 5 + slope * layer.reach * 1.4) * jitter;
        const end = Math.min(CUT, top + len);
        shade += `M${f1(x)} ${f1(top + 1.2)}L${f1(x - (end - top) * 0.28)} ${f1(end)}`;
        if (slope > 0.55 && random() > 0.3) {
          const c = len * 0.6;
          cross += `M${f1(x - 3)} ${f1(top + 4)}L${f1(x + c * 0.4)} ${f1(Math.min(CUT, top + 4 + c))}`;
        }
      } else if (random() > 0.72) {
        const len = (3 + random() * 6) * (n === 3 ? 1 : 0.8);
        ticks += `M${f1(x)} ${f1(top + 2)}l${f1(len * 0.3)} ${f1(len)}`;
      }
    }
    // Form lines: the ridge echoed lower down, broken like a worn stone.
    let form = "";
    for (const offset of [10, 24, 42]) {
      let x = 0;
      while (x < W) {
        const run = 14 + random() * 60;
        if (random() > 0.35) {
          let d = "";
          for (let xx = x; xx < Math.min(W, x + run); xx += 4) {
            const yy = y(xx) + offset * (0.6 + layer.opacity);
            if (yy < CUT - 2) d += `${d ? "L" : "M"}${f1(xx)} ${f1(yy)}`;
          }
          form += d;
        }
        x += run + 6 + random() * 20;
      }
    }
    const g = el("g", { stroke: layer.ink, "stroke-opacity": layer.opacity, fill: "none" }, ridges);
    el("path", { d: shade, "stroke-width": 0.75 }, g);
    el("path", { d: cross, "stroke-width": 0.5, "stroke-opacity": layer.opacity * 0.7 }, g);
    el("path", { d: ticks, "stroke-width": 0.6 }, g);
    el("path", { d: form, "stroke-width": 0.55, "stroke-opacity": layer.opacity * 0.55 }, g);
    el("path", { d: outline, "stroke-width": n === 3 ? 1.5 : 1.1, "stroke-linejoin": "round" }, g);
    // Snow on the high far peaks, picked out in the lightest ink.
    if (n < 2) {
      let snow = "";
      for (let x = 0; x < W; x += 2) if (y(x) < 280 + n * 40) snow += `M${x} ${f1(y(x))}L${x + 2} ${f1(y(x + 2))}`;
      el("path", { d: snow, stroke: "#efeed8", "stroke-width": 2, "stroke-opacity": 0.85, "stroke-linecap": "round" }, g);
    }
  }
  // Stipple in the foreground valleys.
  let dots = "";
  const near = profiles[3];
  for (let i = 0; i < 900; i++) {
    const x = random() * W;
    const y = near(x) + 4 + random() * (CUT - near(x) - 6);
    if (y < CUT - 2) dots += `M${f1(x)} ${f1(y)}h.01`;
  }
  el("path", { d: dots, stroke: "#c8bfa4", "stroke-opacity": 0.5, "stroke-width": 1.4, "stroke-linecap": "round" }, ridges);

  // Field annotations with leader lines.
  const notes = svg.querySelector("#annotations");
  const far = profiles[0];
  const mid = profiles[1];
  let peakX = 800;
  for (let x = 800; x < 1400; x += 4) if (far(x) < far(peakX)) peakX = x;
  const annotate = (x, y, tx, ty, text) => {
    el("path", { d: `M${x} ${f1(y)}L${tx} ${ty}h${tx > x ? 8 : -8}`, class: "leader" }, notes);
    el("circle", { cx: x, cy: f1(y), r: 2.2 }, notes);
    el("text", { x: tx + (tx > x ? 12 : -12), y: ty + 4, "text-anchor": tx > x ? "start" : "end" }, notes).textContent = text;
  };
  annotate(peakX, far(peakX), peakX - 110, far(peakX) - 30, `Pk. main · ${Math.round((CUT - far(peakX)) * 9)} m`);
  annotate(1380, mid(1380), 1300, mid(1380) - 64, "worktree spur");
  annotate(720, profiles[2](720), 760, profiles[2](720) - 58, "foothills of long-running sessions");
}

// ---- Cut face -------------------------------------------------------------------
// Boundaries fold up into a gentle anticline under the main peak; the top is the flat
// erosion surface.
function boundary(k, x) {
  if (k === 0) return CUT;
  if (k === STRATA.length) return H + 6;
  const t = (H - CUT) / STRATA.length;
  const fold = 22 * Math.exp(-(((x - 1020) / 360) ** 2));
  return CUT + 3 + k * t - fold * (0.4 + k * 0.12) + Math.sin(x / 90 + k) * 1.6;
}
function cutFace(svg, choose) {
  const strata = svg.querySelector("#strata");
  const marks = STRATA.map((stratum, k) => {
    const top = [];
    const bottom = [];
    for (let x = -4; x <= W + 4; x += 12) {
      top.push(`${x} ${f1(boundary(k, x))}`);
      bottom.unshift(`${x} ${f1(boundary(k + 1, x))}`);
    }
    const d = `M${top.join("L")}L${bottom.join("L")}Z`;
    const g = el("g", { class: "stratum", "data-scene": stratum.id, tabindex: -1 }, strata);
    el("path", { d, fill: stratum.base }, g);
    el("path", { d, fill: `url(#p-${stratum.rock})`, class: "rock" }, g);
    el("path", { d, class: "edge" }, g);
    const mid = (boundary(k, 1300) + boundary(k + 1, 1300)) / 2;
    const label = el("text", { x: W - 18, y: f1(Math.min(H - 8, mid + 4)), "text-anchor": "end" }, g);
    label.innerHTML = `<tspan class="letter">${stratum.letter}</tspan>  ${stratum.tab} <tspan class="rockname">· ${stratum.name}</tspan>`;
    g.addEventListener("click", () => {
      choose(stratum.id);
      document.getElementById("core").scrollIntoView({ behavior: "smooth", block: "start" });
    });
    return g;
  });
  // The borehole: a core drilled through every layer, the chosen one lit.
  const hole = el("g", { class: "borehole" }, strata);
  el("path", { d: `M1160 ${CUT - 32}V${H}`, class: "bore" }, hole);
  el("path", { d: `M1152 ${CUT - 32}h16M1156 ${CUT - 40}h8`, class: "rig" }, hole);
  el("text", { x: 1172, y: CUT - 30 }, hole).textContent = "bore SW-1";
  const core = el("rect", { x: 1156, width: 8, class: "core" }, hole);
  // Depth ticks along the left edge.
  const ticks = el("g", { class: "ticks" }, strata);
  for (let k = 0; k <= STRATA.length; k++) {
    const y = Math.min(H - 2, boundary(k, 30));
    el("path", { d: `M0 ${f1(y)}h14` }, ticks);
    if (k < STRATA.length) el("text", { x: 20, y: f1(y + 15) }, ticks).textContent = `${k * 28} m`;
  }
  return { marks, core };
}

// ---- Demo client ----------------------------------------------------------------
const DESK = { w: 1240, h: 780 };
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
  status.lastChild.textContent = on ? "In your hands · Replay to reset" : "Replaying field recording";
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

// ---- Wiring ---------------------------------------------------------------------
const svg = document.getElementById("section");
engrave(svg);

const swatch = (stratum, width, height) =>
  `<svg class="swatch" width="${width}" height="${height}" aria-hidden="true"><rect width="100%" height="100%" fill="${stratum.base}"/><rect width="100%" height="100%" fill="url(#p-${stratum.rock})" class="rock"/></svg>`;

const column = document.querySelector(".column");
const tabs = STRATA.map((stratum, n) => {
  const button = document.createElement("button");
  button.type = "button";
  button.role = "tab";
  button.dataset.scene = stratum.id;
  button.setAttribute("aria-controls", "frame");
  button.innerHTML = `${swatch(stratum, stratum.width, 78)}<span><b><i>${stratum.letter}</i>${stratum.tab}</b><small>${stratum.name}</small></span><em>${n * 28}–${(n + 1) * 28} m</em>`;
  button.addEventListener("click", () => select(stratum.id));
  button.addEventListener("keydown", (event) => {
    const move = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
    if (!move) return;
    event.preventDefault();
    const next = STRATA[(n + move + STRATA.length) % STRATA.length];
    select(next.id);
    tabs[STRATA.indexOf(next)].focus();
  });
  column.append(button);
  return button;
});

const legend = document.querySelector(".legend");
for (const stratum of STRATA) {
  const li = document.createElement("li");
  li.innerHTML = `${swatch(stratum, 30, 18)}<span>${stratum.letter} · ${stratum.name}</span>`;
  legend.append(li);
}

const { marks, core } = cutFace(svg, select);

function select(id) {
  current = id;
  const k = STRATA.findIndex((each) => each.id === id);
  const stratum = STRATA[k];
  for (const mark of marks) mark.classList.toggle("on", mark.dataset.scene === id);
  for (const tab of tabs) {
    const on = tab.dataset.scene === id;
    tab.setAttribute("aria-selected", on);
    tab.tabIndex = on ? 0 : -1;
  }
  const top = boundary(k, 1160);
  core.setAttribute("y", f1(top));
  core.setAttribute("height", f1(Math.min(H, boundary(k + 1, 1160)) - top));
  document.getElementById("fig").textContent = `Fig. 2: core sample ${stratum.letter}, ${stratum.tab}`;
  document.getElementById("caption").textContent = stratum.caption;
  document.getElementById("full").href = url(id, false);
  load();
}
select("hero");
