// Round markers with an icon and a name chip (none on phones) on figures in the scene, which
// is cropped to cover its box around the hero's --focus, moved as far as it takes to keep
// every pin in view (bottom-aligned, like the scene's ?bg mode). Markers and clouds are
// drawn in the scene's own pixels, within MIN_U and MAX_U.
const scene = document.querySelector(".scene");
const hero = document.querySelector(".hero");
const pins = [...document.querySelectorAll(".pins [data-x]")];
const MIN_U = 1.5;
const MAX_U = 3;
const phone = matchMedia("(max-width: 760px)");
/** The least room between a pin and the scene's side: half a marker, and the gap a chip keeps. */
const edge = (u) => (phone.matches ? 20 : 11 * u + 9);
/** Scene pixels between a figure and the bottom of its marker. */
const LIFT = 14;
// A pin with data-lift sets its own, for a figure tucked under something.

const OUTLINE = "#0b110f";
// Clouds in Moss surfaces: the panel, lit by the popover tone, shaded by the background.
const FILL = "#26281df0";
const RIM = "#3a3c2df0";
const SHADE = "#1e1f15f0";

/** Paints a mask of art pixels: outline around it, a lit top rim, a shaded underside,
 * and with colors.halo a ring of that colour around the outline. */
function paint(canvas, w, h, inside, colors) {
  canvas.width = w;
  canvas.height = h;
  const g = canvas.getContext("2d");
  const at = (x, y) => x >= 0 && y >= 0 && x < w && y < h && inside(x, y);
  const edge = (x, y) => !at(x, y) && (at(x - 1, y) || at(x + 1, y) || at(x, y - 1) || at(x, y + 1));
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      let color;
      if (at(x, y)) {
        if (colors.dot?.(x, y)) color = OUTLINE;
        else if (!at(x, y - 1)) color = colors.rim;
        else if (!at(x, y + 1) || !at(x, y + 2)) color = colors.shade;
        else color = colors.fill;
      } else if (edge(x, y)) {
        color = OUTLINE;
      } else if (colors.halo && (edge(x - 1, y) || edge(x + 1, y) || edge(x, y - 1) || edge(x, y + 1))) {
        color = colors.halo;
      }
      if (color) {
        g.fillStyle = color;
        g.fillRect(x, y, 1, 1);
      }
    }
}

/** Icons on the markers, by pin name, centred. */
const ICONS = {
  Client: ["#########", "#.#.#####", "#########", "#.......#", "#.......#", "#.......#", "#########"],
  Agents: ["....#....", "..#####..", ".#.....#.", ".#.#.#.#.", ".#.....#.", ".#.###.#.", "..#####.."],
  Jukebox: ["...######", "...#....#", "...#....#", "...#....#", ".###..###", "####.####", ".##...##."],
  Board: ["###.###.###", "###.###.###", "........###", "###.......", "###........"],
  Workers: ["#########", "##.....##", "#.#...#.#", "#..#.#..#", "#...#...#", "#..#.#..#", "#.#...#.#", "##.....##", "#########"],
};

/** The marker canvas, in art pixels: the button, its outline and a halo. */
const SIZE = 21;

/** Marker and chip colours: Moss gold with a cream-lit rim, in a faint cream halo; open,
 * the page's cream in a faint sand halo. */
const GOLD = { fill: "#dcc465", rim: "#e4d28d", shade: "#a4934c", halo: "#f0e8c84d" };
const CREAM = { fill: "#f0e8c8", rim: "#f5f0db", shade: "#ada790", halo: "#b8b39a66" };
const colours = (open) => (open ? CREAM : GOLD);

/** A round button with the pin's icon, sitting on the bottom centre. */
function marker(canvas, open, name) {
  const inside = (x, y) => (x - 10) ** 2 + (y - 10) ** 2 <= 56;
  const glyph = ICONS[name] ?? [];
  const ox = 10 - Math.floor(((glyph[0]?.length ?? 1) - 1) / 2);
  const oy = 10 - Math.floor((glyph.length - 1) / 2);
  paint(canvas, SIZE, SIZE, inside, { ...colours(open), dot: (x, y) => glyph[y - oy]?.[x - ox] === "#" });
}

/** The name chip: a pill tucked behind the marker, w art pixels wide, round at its far end. */
const CHIP_H = 13;
function chip(canvas, w, open, flip) {
  const r = (CHIP_H - 1) / 2;
  const inside = (x, y) => {
    const fx = flip ? w - 1 - x : x;
    if (y < 2 || y > CHIP_H - 3) return false;
    const cx = w - 2 - r + 2;
    if (fx <= cx) return true;
    return (fx - cx) ** 2 + (y - r) ** 2 <= (r - 2) ** 2 + 1;
  };
  paint(canvas, w, CHIP_H, inside, colours(open));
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

/**
 * A cloud around a bw×bh box, trailing down to x = tx; `below` turns it upside down,
 * trailing up, with the light still from above. Returns its size and the box's top.
 */
function cloud(canvas, bw, bh, tx, seed, below) {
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
    const py = below ? h - y - 0.5 : y + 0.5;
    if (px >= M && px <= M + bw && py >= M && py <= M + bh) return true;
    return puffs.some(([cx, cy, r]) => (px - cx) ** 2 + (py - cy) ** 2 <= r * r);
  };
  paint(canvas, w, h, inside, { fill: FILL, rim: RIM, shade: SHADE });
  return [w, h, below ? T : M];
}

/** The scene's crop: scale, scene pixels per art pixel, and where its origin lands. */
let view;

/** Puts a pin at scene pixel (sx, sy), hidden above or below the crop, and lays out its cloud. */
function put(pin, i, sx, sy) {
  const { s, u, left, top } = view;
  // The narrowest phones cannot fit them all: the outer markers stay at the edge.
  const x = Math.min(Math.max(left + sx * s, edge(u)), scene.clientWidth - edge(u));
  const y = top + sy * s;
  pin.style.setProperty("--x", x + "px");
  pin.style.setProperty("--y", y + "px");
  pin.hidden = y < scene.offsetTop || y > scene.offsetTop + scene.clientHeight;
  if (pin.hidden) return;

  const lift = Number(pin.dataset.lift ?? LIFT);
  const icon = pin.querySelector("button > canvas");
  marker(icon, pin.classList.contains("open"), pin.querySelector("button").getAttribute("aria-label"));
  icon.style.width = SIZE * u + "px";
  icon.style.height = SIZE * u + "px";
  pin.querySelector("button").style.paddingBottom = lift * u + "px";
  layTag(pin, x, lift);

  // The cloud sits above the marker, to its left for .l pins, kept on the page; with no
  // room above, it hangs below the marker instead.
  const bubble = pin.querySelector(".bubble");
  const text = bubble.querySelector("span");
  const bw = Math.ceil(text.offsetWidth / u);
  const bh = Math.ceil(text.offsetHeight / u);
  const want = pin.classList.contains("l") ? x - (bw + M) * u : x - (M + 5) * u;
  const boxLeft = Math.min(Math.max(want, 8), hero.clientWidth - 8 - (bw + 2 * M) * u);
  const tx = Math.round((x - boxLeft) / u);
  const above = (SIZE + 1 + lift + bh + M + T) * u;
  const below = y - above < 8;
  const [w, h, textTop] = cloud(bubble.querySelector("canvas"), bw, bh, tx, 7 + i * 101, below);
  Object.assign(bubble.style, {
    left: boxLeft - x + "px",
    top: (below ? -(lift - 1) * u : -((SIZE + 1 + lift) * u + h * u)) + "px",
    width: w * u + "px",
    height: h * u + "px",
  });
  text.style.left = M * u + "px";
  text.style.top = textTop * u + "px";
}

/** The name chip beside the marker, on its right unless that runs off the hero. Phones have
 * no room for them: the cloud names the pin. */
function layTag(pin, x, lift) {
  const { u } = view;
  let tag = pin.querySelector(".tag");
  if (phone.matches) return tag?.remove();
  if (!tag) {
    tag = document.createElement("span");
    tag.className = "tag";
    tag.append(document.createElement("canvas"), document.createElement("span"));
    pin.querySelector("button").append(tag);
  }
  const name = pin.querySelector("button").getAttribute("aria-label");
  const text = tag.querySelector("span");
  text.textContent = name;
  const tw = Math.ceil(text.offsetWidth / u);
  const w = 11 + 3 + tw + 6;
  // Right of the marker, else left; with no room either side, no chip.
  const y = view.top + pin.dataset.y * view.s;
  const top = y - (lift + 4 + CHIP_H) * u;
  const box = (l, r) => ({ l, r, t: top, b: top + CHIP_H * u });
  const free = (b) => b.l >= 8 && b.r <= hero.clientWidth - 8 && ![...laid].some(([p, o]) => p !== pin && o.l < b.r && b.l < o.r && o.t < b.b && b.t < o.b);
  const right = box(x - 11 * u, x + w * u);
  const left = box(x - w * u, x + 11 * u);
  const flip = !free(right);
  if (flip && !free(left)) return tag.remove();
  laid.set(pin, flip ? left : right);
  chip(tag.querySelector("canvas"), w, pin.classList.contains("open"), flip);
  Object.assign(tag.style, {
    width: w * u + "px",
    height: CHIP_H * u + "px",
    bottom: (lift + 4) * u + "px",
    left: flip ? `calc(50% - ${w * u}px)` : "50%",
  });
  Object.assign(text.style, { left: (flip ? 6 : 14) * u + "px" });
}

/** Chips laid out so far in this pass, as hero boxes. */
let laid = new Map();

/** The focus nearest to `focus` whose crop holds every pin, or centres them if none does. */
function fit(s, u, sw, focus) {
  const spare = 912 * s - sw;
  if (spare <= 0) return focus;
  const xs = pins.map((pin) => pin.dataset.x * s);
  const least = (Math.max(...xs) + edge(u) - sw) / spare;
  const most = (Math.min(...xs) - edge(u)) / spare;
  const wanted = least > most ? (least + most) / 2 : Math.min(Math.max(focus, least), most);
  return Math.min(Math.max(wanted, 0), 1);
}

/** CSS pixels per art pixel: whole device pixels where that is close, for even squares. */
function artPixel(s) {
  const u = Math.min(Math.max(s, MIN_U), MAX_U);
  const whole = Math.round(u * devicePixelRatio) / devicePixelRatio;
  return Math.abs(whole - u) < u / 5 ? whole : u;
}

function place() {
  laid = new Map();
  const sw = scene.clientWidth;
  const sh = scene.clientHeight;
  if (!sw || !sh) return;
  const s = Math.max(sw / 912, sh / 392);
  const u = artPixel(s);
  const focus = fit(s, u, sw, Number(getComputedStyle(hero).getPropertyValue("--focus")) / 100);
  scene.contentDocument?.body?.style.setProperty("--focus", focus * 100 + "%");
  view = {
    s,
    u,
    left: scene.offsetLeft + (sw - 912 * s) * focus,
    top: scene.offsetTop + sh - 392 * s,
  };
  hero.querySelector(".pins").style.setProperty("--u", view.u + "px");
  pins.forEach((pin, i) => put(pin, i, pin.dataset.x, pin.dataset.y));
}

function setOpen(pin, open) {
  if (pin.classList.contains("open") === open) return;
  pin.classList.toggle("open", open);
  pin.querySelector("button").setAttribute("aria-expanded", open);
  if (view) put(pin, pins.indexOf(pin), pin.dataset.x, pin.dataset.y);
}
/** Close a pin the pointer or keyboard focus is still on: hover and that focus show the
 * cloud too, so it stays shut until both have left the pin. */
const held = ":hover, :has(:focus-visible)";
function shut(pin) {
  setOpen(pin, false);
  if (pin.matches(held)) pin.classList.add("shut");
}
for (const pin of pins) {
  pin.querySelector("button").addEventListener("click", (event) => {
    event.stopPropagation();
    const open = !pin.classList.contains("open");
    for (const other of pins) if (other !== pin) setOpen(other, false);
    if (open) {
      pin.classList.remove("shut");
      setOpen(pin, true);
    } else shut(pin);
  });
  pin.addEventListener("pointerleave", () => pin.matches(":has(:focus-visible)") || pin.classList.remove("shut"));
  pin.addEventListener("focusout", (event) => pin.contains(event.relatedTarget) || pin.matches(":hover") || pin.classList.remove("shut"));
}
document.addEventListener("click", (event) => {
  for (const pin of pins) if (!pin.contains(event.target)) setOpen(pin, false);
});

// The radio on the rail and the Jukebox cloud's Play it! play the OST in the demo or pause it
// (demo.js).
const ostPin = pins.find((pin) => pin.hasAttribute("data-ost"));
/** The radio in scene pixels, antenna included (forest.js radio(), based at 702, 146). */
const RADIO = { left: 701, top: 131, right: 717, bottom: 146 };
/** Whether (clientX, clientY) is on the radio; a finger gets a few pixels more around it. */
function onRadio({ clientX, clientY }) {
  if (!view || !ostPin || ostPin.hidden) return false;
  const box = hero.getBoundingClientRect();
  const sx = (clientX - box.left - view.left) / view.s;
  const sy = (clientY - box.top - view.top) / view.s;
  const pad = Math.max(1, 12 / view.s - 4);
  return sx >= RADIO.left - pad && sx <= RADIO.right + pad && sy >= RADIO.top - pad && sy <= RADIO.bottom + pad;
}
const askOst = () => document.dispatchEvent(new CustomEvent("slop-ost"));
ostPin?.querySelector(".play").addEventListener("click", askOst);
// The marker's button reaches over the antenna: a click there, off the marker and its
// chip, is the radio's.
ostPin?.querySelector("button").addEventListener("click", (event) => {
  if (event.target === event.currentTarget && onRadio(event)) askOst();
});
const elsewhere = (event) => !event.target.closest("a, button, .bubble") && onRadio(event);
hero.addEventListener("click", (event) => elsewhere(event) && askOst());
hero.addEventListener("pointermove", (event) => {
  hero.style.cursor = elsewhere(event) ? "pointer" : "";
});
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") for (const pin of pins) if (pin.matches(`.open, ${held}`)) shut(pin);
});
// The demo's steps carry markers like the pins', a number on each; the current one is
// cream, like an open pin. Drawn a little smaller than the pins.
ICONS["1"] = ["..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###."];
ICONS["2"] = [".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####"];
ICONS["3"] = [".###.", "#...#", "....#", "..##.", "....#", "#...#", ".###."];
ICONS["4"] = ["...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#."];
const steps = [...document.querySelectorAll(".scenes button")];
function drawSteps() {
  const u = phone.matches ? 1.25 : 1.5;
  steps.forEach((button, i) => {
    const canvas = button.querySelector(".n");
    marker(canvas, button.getAttribute("aria-pressed") === "true", String(i + 1));
    canvas.style.width = canvas.style.height = SIZE * u + "px";
    button.style.setProperty("--u", u + "px");
  });
}
new MutationObserver(drawSteps).observe(document.querySelector(".scenes"), { subtree: true, attributeFilter: ["aria-pressed"] });
phone.addEventListener("change", drawSteps);
drawSteps();

// Once the scene is up, the markers hop one after another, in whole art pixels like the
// scene, to show they open.
const HOP = [-2, -3, -3, -2, 0, -1, 0];
function jump(pin) {
  const button = pin.querySelector("button");
  HOP.forEach((dy, i) => setTimeout(() => (button.style.translate = dy ? `-50% ${dy * view.u}px` : ""), i * 70));
}
// The scene is up once its first frame is drawn (forest.js sets renderFrame as it does).
// Then it fades in with the pins, and they hop.
function sceneUp() {
  if (hero.classList.contains("ready") || !scene.contentWindow?.renderFrame) return;
  hero.classList.add("ready");
  place();
  setTimeout(() => view && pins.forEach((pin, i) => setTimeout(() => jump(pin), i * 180)), 500);
}
scene.addEventListener("load", sceneUp);
sceneUp();
new ResizeObserver(place).observe(scene);
scene.addEventListener("load", place);
document.fonts.ready.then(place);
place();
