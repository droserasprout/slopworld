// Round "?" markers on figures in the scene, which is cropped to cover its box around
// the hero's --focus (bottom-aligned, like the scene's ?bg mode). Markers and clouds
// are drawn in the scene's own pixels, never smaller than MIN_U.
const scene = document.querySelector(".scene");
const hero = document.querySelector(".hero");
const pins = [...document.querySelectorAll(".pins [data-x]")];
const MIN_U = 1.5;
/** Scene pixels between a figure and the bottom of its marker. */
const LIFT = 14;

const OUTLINE = "#0b110f";
const FILL = "#243633f0";
const RIM = "#3e5854f0";
const SHADE = "#1a2826f0";

/** Paints a mask of art pixels: outline around it, a lit top rim, a shaded underside. */
function paint(canvas, w, h, inside, colors) {
  canvas.width = w;
  canvas.height = h;
  const g = canvas.getContext("2d");
  const at = (x, y) => x >= 0 && y >= 0 && x < w && y < h && inside(x, y);
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      let color;
      if (at(x, y)) {
        if (colors.dot?.(x, y)) color = OUTLINE;
        else if (!at(x, y - 1)) color = colors.rim;
        else if (!at(x, y + 1) || !at(x, y + 2)) color = colors.shade;
        else color = colors.fill;
      } else if (at(x - 1, y) || at(x + 1, y) || at(x, y - 1) || at(x, y + 1)) {
        color = OUTLINE;
      }
      if (color) {
        g.fillStyle = color;
        g.fillRect(x, y, 1, 1);
      }
    }
}

const QUESTION = [".###.", "#...#", "....#", "..##.", "..#..", ".....", "..#.."];

/** A 15×15 round button with a question mark, sitting on the bottom centre. */
function marker(canvas, open) {
  const inside = (x, y) => (x - 7) ** 2 + (y - 7) ** 2 <= 37;
  paint(canvas, 15, 15, inside, {
    fill: open ? "#d1d970" : "#a9ae5c",
    rim: open ? "#eef0a8" : "#c9cf78",
    shade: open ? "#9fa64e" : "#7d8243",
    dot: (x, y) => QUESTION[y - 4]?.[x - 5] === "#",
  });
}

/** A seeded random, so each pin keeps its cloud's shape across resizes. */
function rng(seed) {
  return () => {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647;
  };
}

const M = 9; // puffs and outline around the text box
const T = 11; // the trail of puffs under it

/** A cloud around a bw×bh box at (M, M), trailing down to x = tx. */
function cloud(canvas, bw, bh, tx, seed) {
  const w = bw + 2 * M;
  const h = bh + M + T;
  const rand = rng(seed);
  const puffs = [];
  // A few big uneven puffs on top, small ones underneath, round ends.
  for (let x = M + 4 + rand() * 3; x < M + bw - 3; x += 9 + rand() * 7)
    puffs.push([x, M + 2 + rand() * 1.5, 5 + rand() * 3.5]);
  for (let x = M + 8 + rand() * 6; x < M + bw - 6; x += 12 + rand() * 10)
    puffs.push([x, M + bh - 1, 3 + rand() * 1.5]);
  const side = Math.min(bh / 2 + 2, 9);
  puffs.push([M + 1, M + bh / 2, side], [M + bw - 1, M + bh / 2, side]);
  const lean = tx < w / 2 ? 1.5 : -1.5;
  puffs.push([tx + lean, M + bh + 4, 2.4], [tx, M + bh + 8.5, 1.4]);
  const inside = (x, y) => {
    const px = x + 0.5;
    const py = y + 0.5;
    if (px >= M && px <= M + bw && py >= M && py <= M + bh) return true;
    return puffs.some(([cx, cy, r]) => (px - cx) ** 2 + (py - cy) ** 2 <= r * r);
  };
  paint(canvas, w, h, inside, { fill: FILL, rim: RIM, shade: SHADE });
  return [w, h];
}

function place() {
  const focus = Number(getComputedStyle(hero).getPropertyValue("--focus")) / 100;
  scene.contentDocument?.body?.style.setProperty("--focus", focus * 100 + "%");
  const sw = scene.clientWidth;
  const sh = scene.clientHeight;
  if (!sw || !sh) return;
  const s = Math.max(sw / 912, sh / 392);
  const u = Math.max(s, MIN_U);
  const left = scene.offsetLeft + (sw - 912 * s) * focus;
  const top = scene.offsetTop + sh - 392 * s;
  const width = hero.clientWidth;
  pins.forEach((pin, i) => {
    const x = left + pin.dataset.x * s;
    const y = top + pin.dataset.y * s;
    pin.style.setProperty("--x", x + "px");
    pin.style.setProperty("--y", y + "px");
    pin.hidden =
      x < scene.offsetLeft ||
      x > scene.offsetLeft + sw ||
      y < scene.offsetTop ||
      y > scene.offsetTop + sh;
    if (pin.hidden) return;

    const icon = pin.querySelector("button canvas");
    marker(icon, pin.classList.contains("open"));
    icon.style.width = 15 * u + "px";
    icon.style.height = 15 * u + "px";
    pin.querySelector("button").style.paddingBottom = LIFT * u + "px";

    // The cloud sits above the marker, to its left for .l pins, kept on the page.
    const bubble = pin.querySelector(".bubble");
    const text = bubble.querySelector("span");
    const bw = Math.ceil(text.offsetWidth / u);
    const bh = Math.ceil(text.offsetHeight / u);
    const want = pin.classList.contains("l") ? x - (bw + M) * u : x - (M + 5) * u;
    const boxLeft = Math.min(Math.max(want, 8), width - 8 - (bw + 2 * M) * u);
    const tx = Math.round((x - boxLeft) / u);
    const [w, h] = cloud(bubble.querySelector("canvas"), bw, bh, tx, 7 + i * 101);
    Object.assign(bubble.style, {
      left: boxLeft - x + "px",
      top: -((16 + LIFT) * u + h * u) + "px",
      width: w * u + "px",
      height: h * u + "px",
    });
    text.style.left = text.style.top = M * u + "px";
  });
}

function setOpen(pin, open) {
  if (pin.classList.contains("open") === open) return;
  pin.classList.toggle("open", open);
  pin.querySelector("button").setAttribute("aria-expanded", open);
  marker(pin.querySelector("button canvas"), open);
}
for (const pin of pins) {
  pin.querySelector("button").addEventListener("click", (event) => {
    event.stopPropagation();
    const open = !pin.classList.contains("open");
    for (const other of pins) if (other !== pin) setOpen(other, false);
    setOpen(pin, open);
  });
}
document.addEventListener("click", (event) => {
  for (const pin of pins) if (!pin.contains(event.target)) setOpen(pin, false);
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") for (const pin of pins) setOpen(pin, false);
});
new ResizeObserver(place).observe(scene);
scene.addEventListener("load", place);
document.fonts.ready.then(place);
place();
