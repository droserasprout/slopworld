// Vellum: engraved botanical line art drawn into [data-engrave] at load, and the plate's
// demo frame. The plate shows a scripted replay of the real client; the first click or key
// inside it (or "Take it in hand") gives it to the reader.

// ---- engravings: fern, sprig, leaf and moss, each from a seeded random walk ----

const NS = "http://www.w3.org/2000/svg";
const INK = "#d9cf9e";

function random(seed) {
  let s = seed * 9301 + 49297;
  return () => ((s = (s * 16807) % 2147483647) - 1) / 2147483646;
}
const f = (n) => n.toFixed(1);
const line = (pts) => "M" + pts.map(([x, y]) => `${f(x)} ${f(y)}`).join("L");
const curve = (pts) => {
  // A smooth path through the points (Catmull-Rom as cubic Béziers).
  let d = `M${f(pts[0][0])} ${f(pts[0][1])}`;
  for (let i = 0; i < pts.length - 1; i++) {
    const [p0, p1, p2, p3] = [pts[i - 1] || pts[i], pts[i], pts[i + 1], pts[i + 2] || pts[i + 1]];
    const c1 = [p1[0] + (p2[0] - p0[0]) / 6, p1[1] + (p2[1] - p0[1]) / 6];
    const c2 = [p2[0] - (p3[0] - p1[0]) / 6, p2[1] - (p3[1] - p1[1]) / 6];
    d += `C${f(c1[0])} ${f(c1[1])} ${f(c2[0])} ${f(c2[1])} ${f(p2[0])} ${f(p2[1])}`;
  }
  return d;
};
const rot = ([x, y], a) => [x * Math.cos(a) - y * Math.sin(a), x * Math.sin(a) + y * Math.cos(a)];

/** A leaf blade from `base` along angle `a`: outline, midrib, and hatching on its shaded side. */
function blade(out, base, a, len, width, rand, { lobes = 0, hatch = 0.6 } = {}) {
  const at = (u, side) => {
    let w = width * Math.sin(Math.PI * Math.pow(u, 0.8)) * (1 - 0.15 * u);
    if (lobes) w *= 0.72 + 0.28 * Math.abs(Math.sin(u * lobes * Math.PI));
    const [x, y] = rot([u * len, side * w + Math.sin(u * 3) * width * 0.15], a);
    return [base[0] + x, base[1] + y];
  };
  const n = Math.max(10, lobes * 6);
  const left = [], right = [];
  for (let i = 0; i <= n; i++) { left.push(at(i / n, -1)); right.push(at(i / n, 1)); }
  out.outline.push(curve(left) + curve(right.reverse()).replace("M", "L"));
  out.rib.push(curve([0, 0.5, 1].map((u) => at(u, 0))));
  // Engraver's hatching: short strokes from the midrib towards one edge.
  const strokes = Math.round(len / 4 * hatch);
  for (let i = 1; i < strokes; i++) {
    const u = i / strokes;
    const m = at(u, 0), e = at(Math.min(1, u + 0.04), 1);
    const k = 0.55 + rand() * 0.35;
    out.hatch.push(line([m, [m[0] + (e[0] - m[0]) * k, m[1] + (e[1] - m[1]) * k]]));
  }
}

function svg(w, h, out, stroke = 1) {
  const g = (d, width, opacity) => `<path d="${d.join("")}" stroke-width="${width}" opacity="${opacity}"/>`;
  return `<svg xmlns="${NS}" viewBox="0 0 ${w} ${h}" preserveAspectRatio="xMidYMid meet" fill="none" stroke="${INK}" stroke-linecap="round" stroke-linejoin="round">
    ${g(out.stem, 1.4 * stroke, 0.8)}${g(out.outline, 0.9 * stroke, 0.75)}${g(out.rib, 0.6 * stroke, 0.6)}${g(out.hatch, 0.45 * stroke, 0.5)}
    ${out.dots.map(([x, y, r]) => `<circle cx="${f(x)}" cy="${f(y)}" r="${f(r)}" stroke-width="${0.7 * stroke}" opacity="0.75"/>`).join("")}
  </svg>`;
}
const sheet = () => ({ stem: [], outline: [], rib: [], hatch: [], dots: [] });

/** A fern frond rising from the bottom, its pinnae lobed and shaded. */
function fern(rand) {
  const out = sheet();
  const W = 420, H = 620, len = 560, bend = 0.22;
  const P = (t) => [W * 0.42 + bend * len * t * t - 30 * Math.sin(t * 2), H - 10 - len * t];
  const stem = [];
  for (let t = 0; t <= 1.0001; t += 0.05) stem.push(P(t));
  out.stem.push(curve(stem));
  const count = 26;
  for (let i = 0; i < count; i++) {
    const t = 0.1 + (i / count) * 0.88;
    const [x, y] = P(t);
    const [x2, y2] = P(t + 0.01);
    const dir = Math.atan2(y2 - y, x2 - x);
    for (const side of [-1, 1]) {
      const tt = t + (side > 0 ? 0.012 : 0);
      const len2 = len * 0.3 * Math.pow(Math.sin(Math.PI * (tt * 0.86 + 0.08)), 0.9) * (1 - 0.5 * tt);
      const angle = dir + side * (1.2 - 0.5 * tt) + (rand() - 0.5) * 0.08;
      blade(out, P(tt), angle, len2, len2 * 0.2, rand, { lobes: Math.max(2, Math.round(len2 / 14)), hatch: side > 0 ? 0.9 : 0.35 });
    }
  }
  // The fiddlehead of a second, unopened frond.
  const spiral = [];
  for (let a = 0; a < 5.6; a += 0.25) {
    const r = 34 * Math.exp(-0.32 * a);
    spiral.push([W * 0.2 + r * Math.cos(a + 2.4), H - 250 + r * Math.sin(a + 2.4)]);
  }
  out.stem.push(curve([[W * 0.36, H - 10], [W * 0.28, H - 120], [W * 0.15, H - 210], ...spiral]));
  return svg(W, H, out);
}

/** A horizontal sprig: a gently waving stem with alternate leaves and a few berries. */
function sprig(rand) {
  const out = sheet();
  const W = 320, H = 60;
  const P = (t) => [20 + t * (W - 40), H / 2 + Math.sin(t * Math.PI * 2 + rand() * 0.01) * 6];
  const pts = [];
  for (let t = 0; t <= 1.0001; t += 0.05) pts.push(P(t));
  out.stem.push(curve(pts));
  for (let i = 1; i < 9; i++) {
    const t = i / 9;
    const side = i % 2 ? -1 : 1;
    const from = P(t);
    const a = (side < 0 ? -0.75 : 0.75) + (t < 0.5 ? Math.PI : 0) * 0 + (rand() - 0.5) * 0.2;
    const dir = t < 0.5 ? Math.PI - a : a;
    blade(out, from, side < 0 ? -Math.abs(dir) : Math.abs(dir), 20 + rand() * 8, 6, rand, { hatch: 0.8 });
  }
  out.dots.push([W / 2, H / 2 - 2, 3.2], [W / 2 - 8, H / 2 + 5, 2.4], [W / 2 + 8, H / 2 + 5, 2.4]);
  return svg(W, H, out, 0.9);
}

/** A single leaf with its stalk, for the plate's corners. */
function leaf(rand) {
  const out = sheet();
  out.stem.push(curve([[4, 4], [16, 14], [26, 26]]));
  blade(out, [26, 26], Math.PI / 4 + (rand() - 0.5) * 0.1, 64, 17, rand, { hatch: 1.1 });
  blade(out, [16, 14], -0.1, 30, 8, rand, { hatch: 0.9 });
  blade(out, [16, 14], Math.PI / 2 + 0.15, 30, 8, rand, { hatch: 0.9 });
  return svg(100, 100, out);
}

/** A cushion of moss: a low mound of leafy shoots with spore capsules on tall stalks. */
function moss(rand) {
  const out = sheet();
  const W = 520, H = 120;
  for (let i = 0; i < 90; i++) {
    const x = 30 + rand() * (W - 60);
    const mound = Math.sin(((x - 30) / (W - 60)) * Math.PI);
    const h = 10 + mound * 26 * (0.6 + rand() * 0.5);
    const lean = (rand() - 0.5) * 8;
    out.rib.push(curve([[x, H - 6], [x + lean * 0.5, H - 6 - h * 0.6], [x + lean, H - 6 - h]]));
    for (let k = 0.25; k < 1; k += 0.18) {
      const y = H - 6 - h * k, s = 4 * (1 - k * 0.5);
      out.hatch.push(line([[x + lean * k, y], [x + lean * k - s, y - s * 0.7]]), line([[x + lean * k, y], [x + lean * k + s, y - s * 0.7]]));
    }
  }
  for (let i = 0; i < 9; i++) {
    const x = 70 + rand() * (W - 140);
    const top = 6 + rand() * 30, bend = (rand() - 0.5) * 30;
    out.stem.push(curve([[x, H - 30], [x + bend * 0.3, (H - 30 + top) / 2], [x + bend, top + 8]]));
    out.outline.push(`M${f(x + bend - 3)} ${f(top + 8)}a3 7 ${f(bend)} 1 1 6 0a3 7 ${f(bend)} 1 1 -6 0`);
    out.rib.push(line([[x + bend, top - 4], [x + bend + 3, top - 9]]));
  }
  out.stem.push(line([[16, H - 5], [W - 16, H - 5]]));
  return svg(W, H, out);
}

const drawings = { fern, sprig, leaf, moss };
for (const el of document.querySelectorAll("[data-engrave]")) {
  el.innerHTML = drawings[el.dataset.engrave](random(Number(el.dataset.seed) || 1));
}

// ---- the plate ----

const DEMO = new URL("../../app/demo.html", location.href);
const DRIVE = "slop-demo-drive";
const frame = document.querySelector(".viewport iframe");
const viewport = frame.parentElement;
const plate = document.querySelector(".plate-section");
const state = document.querySelector("#state");
const caption = document.querySelector("#caption");
const full = document.querySelector("#full");
const buttons = [...document.querySelectorAll("[data-scene]")];
let scene = "hero";

function url(name) {
  const u = new URL(DEMO);
  u.searchParams.set("scene", name);
  if (viewport.clientWidth < 640 && name !== "library") u.searchParams.set("sidebar", "0");
  return u.href;
}

function inHand(on) {
  plate.classList.toggle("driving", on);
  state.textContent = on
    ? "The plate is yours: the replay has stopped. Begin again to restore it."
    : "The replay is running. Click within the plate to take it in hand.";
}

function show(name) {
  scene = name;
  inHand(false);
  for (const b of buttons) {
    const on = b.dataset.scene === name;
    b.setAttribute("aria-pressed", String(on));
    if (on) caption.textContent = b.dataset.caption;
  }
  document.querySelector("#plate-title span").textContent =
    buttons.find((b) => b.dataset.scene === name).querySelector("span").textContent;
  document.querySelector("#plate-title").firstChild.textContent =
    `Plate ${buttons.find((b) => b.dataset.scene === name).querySelector("i").textContent.replace(".", "")} · `;
  full.href = new URL(`?scene=${name}`, DEMO).href;
  if (frame.src) frame.contentWindow.location.replace(url(name));
  else frame.src = url(name);
}

frame.addEventListener("load", () => {
  for (const type of ["pointerdown", "keydown"]) {
    frame.contentWindow.addEventListener(type, (e) => e.isTrusted && inHand(true), { capture: true });
  }
});
for (const b of buttons) b.addEventListener("click", () => show(b.dataset.scene));
document.querySelector("#replay").addEventListener("click", () => show(scene));
document.querySelector("#take").addEventListener("click", () => {
  frame.contentWindow.postMessage(DRIVE, location.origin);
  inHand(true);
  frame.focus({ preventScroll: true });
});

function fit() {
  const w = viewport.clientWidth;
  const base = w < 640 ? w / 0.92 : Math.max(w, 1100);
  const s = w / base;
  frame.style.width = `${base}px`;
  frame.style.height = `${viewport.clientHeight / s}px`;
  frame.style.transform = `scale(${s})`;
}
// The client focuses its terminal as it loads. Until the visitor clicks into the frame,
// tabs into it or takes over, keep keys (scrolling, shortcuts) on this page, so a stray
// key neither types into the demo nor stops its replay.
let tabbing = false;
addEventListener("keydown", (e) => (tabbing = e.key === "Tab"), { capture: true });
addEventListener("pointerdown", () => (tabbing = false), { capture: true });
addEventListener("blur", () => setTimeout(() => {
  if (tabbing || document.activeElement !== frame || plate.classList.contains("driving")) return;
  frame.contentDocument?.activeElement?.blur?.();
  frame.blur();
  window.focus();
}));

new ResizeObserver(fit).observe(viewport);
fit();
show(scene);

for (const button of document.querySelectorAll("[data-copy]")) {
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(button.dataset.copy);
      button.textContent = "Copied";
    } catch {
      button.textContent = "Select it";
    }
    setTimeout(() => (button.textContent = "Copy"), 1600);
  });
}
