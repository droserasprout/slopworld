import { drawCrew } from "./crew.js";
import { overlooks, paintOverlook } from "./overlooks.js";
// Looping pixel dioramas. All coordinates are in native pixels.
const params = new URLSearchParams(location.search);
const view = overlooks.find((item) => params.has(item.name));
const night = !view && params.has("moon");
const W = view ? view.w * 2 : night ? 320 : 432,
  H = view ? view.h * 2 : night ? 288 : 243;
const towerX = view ? view.x * 2 : night ? 94 : 132,
  roof = view ? (51 + view.dy) * 2 : night ? 82 : 63;
const canvas = document.querySelector("canvas");
// Embedded behind a page: crop to cover around --focus.
const backdrop = params.has("bg");
if (backdrop) {
  document.body.classList.add("bg");
  if (params.has("focus"))
    document.body.style.setProperty("--focus", params.get("focus") + "%");
  // On phones the page's headline takes the sky left of the tower: the moon hangs right of it.
  if (view?.name === "hollow" && parent.matchMedia("(max-width: 760px)").matches)
    view.moon = 394;
}
canvas.width = W;
canvas.height = H;
canvas.style.setProperty("--ratio", W / H);
if (view) document.title = view.title + " · Lookout";
if (night) document.title = "Moon watch · Lookout";
const ctx = canvas.getContext("2d");
const tau = Math.PI * 2;
const { round: R, sin, cos, abs, floor, sqrt } = Math;
let seed = night ? 311 : 721;
function rand() {
  return (seed = (seed * 16807) % 2147483647) / 2147483647;
}
function box(c, x, y, w = 1, h = 1) {
  ctx.fillStyle = c;
  ctx.fillRect(R(x), R(y), R(w), R(h));
}
function line(c, x, y, u, v, size = 1) {
  const n = Math.max(1, Math.ceil(Math.max(abs(u - x), abs(v - y))));
  for (let i = 0; i <= n; i++)
    box(c, x + ((u - x) * i) / n, y + ((v - y) * i) / n, size, size);
}
function oval(c, x, y, rx, ry = rx) {
  for (let j = -ry; j <= ry; j++) {
    const width = R(rx * sqrt(1 - (j / (ry + 0.25)) ** 2));
    box(c, x - width, y + j, 2 * width + 1);
  }
}
// A soft light, painted once per radius and colour, then stamped: gradients are
// slow to build every frame, in Firefox most of all.
const glows = new Map();
function glow(x, y, r, c) {
  const key = r + c;
  let sprite = glows.get(key);
  if (!sprite) {
    const size = Math.max(1, R(2 * r));
    sprite = document.createElement("canvas");
    sprite.width = sprite.height = size;
    const g = sprite.getContext("2d");
    const light = g.createRadialGradient(r, r, 0, r, r, r);
    light.addColorStop(0, c);
    light.addColorStop(1, c.slice(0, 7) + "00");
    g.fillStyle = light;
    g.fillRect(0, 0, size, size);
    glows.set(key, sprite);
  }
  ctx.drawImage(sprite, R(x - r), R(y - r));
}
function vertical(top, bottom, colors) {
  const g = ctx.createLinearGradient(0, top, 0, bottom);
  colors.forEach((c, i) => g.addColorStop(i / (colors.length - 1), c));
  return g;
}
// The trestle, cabin and pine generator are adapted from variants/lookout.
function pine(x, y, height, color, lit) {
  const top = y - height;
  box(color, x, top, 1, height);
  for (let i = 3; i < height * 0.94; i += Math.ceil(height / 14)) {
    const radius = 1 + Math.sqrt(i * height) * (0.13 + rand() * 0.09);
    box(
      color,
      x - radius * 0.56,
      top + i + 3,
      radius * 1.12,
      Math.ceil(height / 10),
    );
    for (const side of [-1, 1]) {
      for (let j = 0; j < radius; j++) {
        const end = top + i + j * 0.48 + rand() * 2;
        box(color, x + j * side, end, 1, 2 + rand() * height * 0.07);
        if (side === -1 && rand() < 0.08) box(lit, x - j, end);
      }
    }
  }
}

function tower() {
  ctx.save();
  ctx.translate(towerX, roof - 102);
  ctx.scale(2, 2);
  const dark = view ? "#231f19" : night ? "#111a22" : "#251c21",
    wood = view ? "#553b24" : night ? "#39404a" : "#633a2a",
    edge = view ? "#b77138" : night ? "#708080" : "#c77642";
  // On the overlooks the watchman stands on the balcony: the cabin is raised to
  // clear his cap and the rail comes up to his waist.
  const up = view ? 10 : 0,
    rail = view ? 67 : 71;
  // Trestle and switchback stair flights.
  for (let level = 0; level < 3; level++) {
    const y = 80 + level * 22,
      r = 13 + level * 2;
    line(dark, -r, y, r + 2, y + 22, 2);
    line(dark, r, y, -r - 2, y + 22, 2);
    box(dark, -r - 4, y + 21, r * 2 + 9, 3);
    box(edge, -r - 4, y + 21, r + 4);
    const side = level % 2 ? 1 : -1;
    for (let j = 0; j < 22; j++) box(wood, (j - 11) * side, y + j, 4, 2);
    line(dark, -11 * side, y - 5, 11 * side, y + 17);
  }
  for (const side of [-1, 1]) {
    line(dark, side * 13 - 1, 79, side * 20 - 1, 153, 4);
    line(wood, side * 13 - 1, 79, side * 20 - 1, 153);
    line(dark, side * 21, 79, side * 14, 90, 2);
  }
  box(dark, -16, 60 - up, 33, 18 + up);
  box(wood, -15, 71, 31, 6);
  for (let i = -14; i < 15; i += 5) {
    box("#ffac36", i, 62 - up, 4, 8 + up);
    box(i < 5 ? "#fff5a3" : "#ffcf51", i, 63 - up, 4, 5 + up);
    box(edge, i, 71, 4);
  }
  if (view) {
    // Furniture against the lit glass: a chair, the fire finder on its stand, and a
    // woodstove with its pipe up to the ceiling.
    ctx.save();
    ctx.beginPath();
    for (let i = -14; i < 15; i += 5) ctx.rect(i, 63 - up, 4, 5 + up);
    ctx.clip();
    const near = "#7c3d17",
      far = "#b0622a";
    box(far, 11, 53, 2, 12);
    box(far, 10, 64, 5, 6);
    box("#ff7a2a", 11, 67, 3, 1);
    box(near, -1, 61, 9, 2);
    box(near, 0, 59, 7, 2);
    box(near, 0, 56, 1, 3);
    box(near, 6, 56, 1, 3);
    box(near, 3, 63, 1, 7);
    box(near, 1, 69, 5, 1);
    box(near, -14, 59, 1, 11);
    box(near, -14, 59, 3, 1);
    box(near, -14, 64, 5, 1);
    box(near, -10, 64, 1, 6);
    ctx.restore();
    box(dark, -33, 77, 14, 3);
    box(edge, -33, 77, 14);
    line(dark, -32, 79, -14, 92, 2);
    line(wood, -32, 79, -14, 92);
    box(dark, -33, rail, 12);
    box(dark, -33, rail, 1, 77 - rail);
  }
  // On the overlooks the deck also reaches past the cabin's far wall, for the radio.
  const deck = view ? 50 : 45;
  box(dark, -22, 77, deck, 3);
  box(edge, -22, 77, deck - 9);
  for (let x = -21; x <= deck - 22; x += 6) box(dark, x, rail, 1, 77 - rail);
  box(dark, -22, rail, deck);
  box(dark, -20, 59 - up, 41, 2);
  for (let j = 0; j < 8; j++) {
    box(dark, -j * 2 - 4, 51 - up + j, 9 + j * 4);
    box(wood, -j * 2 - 4, 51 - up + j, 5 + j);
    box(edge, -j * 2 - 4, 51 - up + j, 2);
  }
  if (view) {
    box(dark, 10, 32 - up, 1, 25);
    box(dark, 7, 39 - up, 7);
    glow(10, 32 - up, 7, "#ff5722aa");
    box("#ff8845", 10, 32 - up);
  } else {
    box(dark, -15, 31, 1, 28);
    box(dark, -18, 37, 7);
    box(dark, -12, 49, 3, 8);
    glow(-15, 31, 7, "#ff5722aa");
    box("#ff8845", -15, 31);
  }
  glow(-3, 66, 37, "#ff801459");
  glow(-6, 66, 16, "#ffb21677");
  box("#fffbd3", -8, 64, 3, 4);

  ctx.restore();
}
const moonX = night ? 226 : 318,
  moonY = night ? 66 : 47;
const horizon = night ? 181 : 159;
const lights = [],
  stars = [];
function landscape() {
  const colors = night
    ? ["#091426", "#15304a", "#236175", "#589991", "#98baa1"]
    : ["#142431", "#44505a", "#b16d65", "#ffaf62", "#ffdd8d"];
  box(vertical(0, horizon - 24, colors), 0, 0, W, H);
  for (let i = 0; i < 360; i++) {
    const x = rand() * W,
      y = rand() * horizon * 0.62;
    if (Math.hypot(x - moonX, y - moonY) < (night ? 34 : 18)) continue;
    box(rand() < 0.4 ? "#ffeabdb0" : "#fff3d247", x, y);
    if (rand() < 0.07) stars.push([x, y, rand() * tau]);
  }
  const rad = night ? 31 : 14;
  glow(moonX, moonY, rad * 3, night ? "#99f8f558" : "#ffb74f69");
  for (let y = -rad; y <= rad; y++)
    for (let x = -rad; x <= rad; x++) {
      if (x * x + y * y > rad * rad) continue;
      if (!night && (x - 6) ** 2 + (y + 5) ** 2 < rad ** 2) continue;
      box(night ? "#f2f4cd" : "#fff6c6", moonX + x, moonY + y);
    }
  if (night)
    for (let i = 0; i < 36; i++) {
      const a = rand() * tau,
        r = rand() * 26;
      oval(
        "#b2d2bb50",
        moonX + cos(a) * r,
        moonY + sin(a) * r,
        1 + floor(rand() * 4),
        1 + floor(rand() * 3),
      );
    }
  // Ragged, horizontally lit banks of cloud.
  for (let i = 0; i < 24; i++) {
    const x = rand() * W,
      y = 50 + rand() * 76;
    for (let j = 0; j < 12; j++)
      box(
        night ? "#baeacf13" : "#ffdda126",
        x + rand() * 56,
        y + floor(rand() * 6),
        rand() * 44,
      );
  }
  const range = night
    ? ["#47717a", "#31566a", "#1d4051", "#123141"]
    : ["#b16a56", "#88505a", "#573e50", "#313444"];
  for (let l = 0; l < 4; l++) {
    let noise = 0;
    for (let x = 0; x < W; x++) {
      noise = noise * 0.92 + rand() * 3.2 - 1.6;
      const k = x + l * 63;
      const y = R(
        horizon - 68 + l * 17 + sin(k / 28) * 13 + sin(k / 11) * 5 + noise,
      );
      box(range[l], x, y, 1, horizon - y + 10);
      if (cos(k / 28) < 0)
        box(night ? "#96daca3d" : "#ffde9052", x, y, 1, rand() * 6);
      if (l > 1) box(range[l], x, y - rand() * l * 1.2, 1, 5);
    }
    box(
      vertical(horizon - 66 + l * 17, horizon + l * 9, [
        night ? "#67c9ca00" : "#ffba7100",
        night ? "#88dddb66" : "#ffcc8577",
      ]),
      0,
      horizon - 85,
      W,
      112,
    );
  }
  for (let i = 0; i < W; i += 2)
    pine(
      i,
      horizon + 1,
      4 + rand() * 10,
      night ? "#163442" : "#272e38",
      "#a38d59",
    );
  box(
    vertical(
      horizon,
      horizon + 55,
      night
        ? ["#538886", "#1d4859", "#142e3b"]
        : ["#efae76", "#795765", "#303844"],
    ),
    0,
    horizon,
    W,
    H - horizon,
  );
  for (let i = 0; i < 1200; i++)
    box(
      rand() < 0.5 ? "#18304244" : "#ffe9ad2a",
      rand() * W,
      horizon + rand() * 56,
      rand() * 13,
    );
  for (let i = 0; i < 120; i++) {
    const y = rand() * 52;
    box(
      night ? "#e4f3c870" : "#ffce8377",
      moonX + (rand() - 0.5) * (22 + y * 0.5) - 4,
      horizon + y,
      rand() * 12,
    );
  }
  // Leave a gap in the firs for the water and moonlight.
  for (let layer = 0; layer < 2; layer++) {
    const color = night
      ? ["#102c37", "#0b1c28"][layer]
      : ["#1e3132", "#121e24"][layer];
    for (let x = 0; x < W; x += 2 + rand() * 3) {
      const d = abs(x - moonX);
      const gap = 45 + layer * 23;
      const y =
        horizon +
        7 +
        layer * 25 +
        Math.max(0, 42 - (d - gap) * 1.45) +
        5 * sin(x / 24);
      if (d < gap) continue;
      const height =
        (14 + rand() * 48 + layer * 15) * Math.min(1, 0.18 + (d - gap) / 42);
      pine(x, y, height, color, night ? "#497877" : "#886347");
      box(color, x - 3, y - 4, 7, 100);
      for (let j = 0; j < 5; j++)
        box(color, x - 8 + rand() * 7, y - 4 + rand() * 7, rand() * 14);
    }
  }
  tower();
  for (const side of [-1, 1]) {
    for (let i = 0; i < 5; i++) {
      const x = side === 1 ? W - i * 9 : i * 10;
      pine(
        x,
        H - 4,
        (H - 18 - i * 33) * (0.77 + rand() * 0.22),
        "#0b191c",
        "#485845",
      );
    }
  }
}
// The patrol walks toward the left on the lookout trails.
const path = (x) =>
  view
    ? R(2 * view.ground(view.w - x / 2))
    : R(H - 58 + (42 * x) / W + 4 * sin(x / 34) + 1.5 * sin(x / 14));
const floorColor = night ? "#102529" : "#18251f";
function trail() {
  for (let x = 0; x < W; x++) {
    const y = path(x);
    const edge = y - 8 - rand() * 5;
    box(floorColor, x, edge, 1, H);
    box(
      night ? "#304746" : "#504634",
      x,
      y - 4 - rand() * 2,
      1,
      9 + rand() * 4,
    );
    for (let j = 0; j < 4; j++)
      box(
        rand() > 0.4 ? "#0c1b2077" : "#d2b77530",
        x,
        y - 4 + rand() * 10,
        rand() * 5,
      );
    for (let j = 0; j < 3; j++) {
      const h = rand() * 9;
      const top = j ? edge - h : y + 10 - h * 0.4;
      line(night ? "#2a5450" : "#424c2a", x, top, x + rand() * 3, top + h);
      if (rand() < 0.3) box(night ? "#81bd9e" : "#c2ad5c", x, top);
    }
    if (rand() < 0.11) lights.push([x, y - rand() * 38 - 8, rand() * tau]);
  }
  // Small rocks, little flowers and spore caps along the verge.
  for (let i = 0; i < 130; i++) {
    const x = R(rand() * W),
      y = path(x) + 11 + R(rand() * 17);
    const r = 1 + floor(rand() * 5);
    oval("#0e191c", x, y, r, Math.ceil(r / 2));
    box(night ? "#345352" : "#545735", x - r / 2, y - r / 2, r);
  }
  for (let i = 0; i < 24; i++) {
    const x = R(rand() * W),
      y = path(x) + 12 + R(rand() * 11);
    box("#a59974", x, y - 2, 1, 3);
    box("#c56c3a", x - 2, y - 3, 5, 2);
    box("#ffc269", x - 1, y - 4, 3);
    box("#ffe8ac", x + 1, y - 3);
  }
}
function foreground() {
  for (let i = 0; i < 460; i++) {
    const x = rand() * W,
      y = path(x) + 11 + rand() * 39;
    const h = rand() * 12;
    line("#081417", x, y, x + h * 0.27, y - h);
    if (rand() < 0.25) box("#698047", x + h * 0.27, y - h);
  }
  for (const side of [0, 1]) {
    const x = side ? W - 3 : 3;
    pine(x, H + 17, night ? 215 : 169, "#071419", "#314339");
    pine(x + (side ? -16 : 16), H + 25, 92, "#08151a", "#3e4c32");
  }
}
// Local origin at the seat. Raised knee, heel hooked over the eave.
function watchman(t) {
  ctx.save();
  if (view) ctx.translate(towerX + 48, roof + 38);
  else ctx.translate(towerX, roof);
  const ink = "#141823",
    coat = night ? "#325975" : "#43594d",
    trim = night ? "#699399" : "#899466",
    skin = "#db8856",
    hat = night ? "#b84732" : "#bd4b25";
  const breath = R(0.6 * sin(6 * tau * t));
  if (view) {
    // Weight on the back foot, one boot turned out toward the rail.
    for (const side of [-1, 1]) {
      const x = side * 5 - 3;
      line(ink, -5, -3, x - 2, 10, 5);
      line("#37424a", -5, -3, x - 1, 10, 2);
      box(ink, x - 2, 10, 8, 4);
      box("#ab6338", x, 10, 5, 2);
    }
  } else {
    // Legs and heavy boots follow the roof pitch.
    line(ink, -3, -6, 9, -11, 7);
    line(ink, 9, -11, 17, -2, 6);
    line("#354151", 2, -6, 10, -10, 4);
    line("#394052", 11, -9, 18, 0, 3);
    line("#6a6460", 11, -10, 18, -2);
    box(ink, 17, -1, 7, 5);
    box(ink, 23, 1, 3, 3);
    box("#a2673f", 19, 0, 5, 2);
    line(ink, 0, -5, 14, -3, 6);
    line(ink, 14, -3, 22, 5, 5);
    line("#2b3243", 2, -4, 14, -2, 4);
    line("#2b3243", 15, -1, 23, 6, 3);
    line("#555767", 14, -2, 21, 4);
    box(ink, 21, 5, 6, 5);
    box(ink, 25, 8, 6, 4);
    box("#915235", 23, 6, 4, 3);
    box("#c37841", 27, 8, 3);
  }
  // Coat and bracing arm.
  oval(ink, -3, -9, 8, 9);
  box(ink, -9, -17, 11, 16);
  box(coat, -8, -16, 9, 13);
  box("#293c3e", -9, -8, 11, 6);
  if (view) {
    // Forearm laid along the rail.
    line(ink, -9, -15, -11, -8, 5);
    line(coat, -9, -15, -11, -8, 3);
    line(trim, -11, -13, -12, -8);
    line(ink, -12, -9, -2, -9, 4);
    line(coat, -11, -8, -3, -8, 2);
    box(skin, -2, -9, 3, 3);
  } else {
    line(ink, -9, -15, -16, -1, 5);
    line(coat, -9, -14, -15, -2, 3);
    line(trim, -10, -14, -16, -2);
    box(ink, -17, 1, 5, 3);
    box(skin, -19, 3, 5, 2);
  }
  box("#b4844d", -8, -3, 9);
  ctx.translate(0, breath);
  // Profile framed by a ribbed wool cap, hair, beard and scarf.
  box(ink, -9, -29, 12, 13);
  box(skin, -5, -27, 9, 9);
  box("#ffb872", 1, -26, 3, 6);
  box("#ffc785", 4, -22, 2, 2);
  box(ink, 2, -24, 2);
  box("#fff1a4", 3, -25);
  box("#532e29", -7, -25, 4, 8);
  box("#ee9b64", -4, -22, 2, 3);
  box("#532e29", -3, -19, 8, 4);
  box("#532e29", 0, -16, 4, 2);
  box("#995538", 3, -19, 2, 2);
  box("#ffc17b", 4, -19, 2);
  box(ink, -10, -31, 14, 6);
  box(ink, -8, -34, 10, 4);
  box(hat, -9, -31, 12, 4);
  box(hat, -7, -33, 8, 3);
  box("#ff9d45", -6, -33, 6);
  box("#ed652b", -10, -28, 15, 3);
  box("#ffb350", -7, -28, 12);
  box("#803330", -10, -26, 4, 2);
  for (let i = -7; i < 4; i += 3) box("#8c3930", i, -27, 1, 2);
  box("#8e3428", -10, -17, 11, 4);
  box("#e26531", -9, -17, 10, 2);
  box("#8b3424", -11, -16, 3, 9);
  box("#ea662d", -11, -16, 2, 8);
  for (let x = -11; x < -8; x += 2) box("#8b3424", x, -7, 1, 2);
  // Pipe and ember. He draws on it twice a loop: the ember flares, then he lets the
  // smoke out in a short run of puffs. Between draws a thin wisp leaves the bowl.
  let since = 24;
  for (const draw of [0.3, 0.78]) since = Math.min(since, ((t - draw + 1) % 1) * 24);
  const flare = since < 1.4 ? sin((Math.PI * since) / 1.4) : 0;
  line(ink, 5, -18, 12, -20);
  box("#67341e", 11, -23, 5, 4);
  box("#c37338", 14, -22, 2, 3);
  box(flare > 0.5 ? "#ffc35a" : "#ff8c38", 11, -23, 5);
  box(flare > 0.5 ? "#fffbe0" : "#fff09a", 13, -23);
  glow(13, -23, R(5 + 5 * flare), "#ff84375e");
  const puff = (x, y, age, rise, drift) => {
    const step = floor(age * 10);
    const size = 1 + floor(age * 3);
    box(
      age < 0.5 ? "#c9cdbf" : "#8f968c",
      x + floor((step * drift) / 3) - (size >> 1),
      y - step * rise,
      size,
      size,
    );
  };
  if (since > 6)
    for (let i = 0; i < 2; i++) puff(13, -26, (t * 6 + i / 2) % 1, 2, 0.5);
  for (let i = 0; i < 4; i++) {
    const age = (since - 1.6 - i * 0.25) / 3.2;
    if (age >= 0 && age < 1) puff(7, -21, age, 2, 3);
  }
  // The near hand keeps the mug on the rail.
  line(ink, -4, -14, 0, -7, 5);
  line(ink, 0, -7, 10, -9, 5);
  line(coat, -4, -14, 0, -7, 4);
  line(coat, 1, -6, 10, -9, 3);
  line(trim, 2, -7, 10, -9);
  box(skin, 10, -9, 4, 3);
  ctx.translate(13, -13);
  box("#9ac6bb", -3, 1, 4, 4);
  box(ink, -2, 2, 2, 2);
  box("#d7ead1", 0, 0, 7, 6);
  box("#609da0", 0, 1, 2, 5);
  box("#7caea2", 0, 5, 7);
  box("#fff9d5", -1, 0, 9);
  box("#98512f", 1, 0, 5);
  for (let i = 0; i < 8; i++) {
    ctx.globalAlpha = 0.78 - i * 0.09;
    box("#fff5d7", 5 + sin(i * 0.75 - t * tau * 12), -1 - i);
  }
  ctx.restore();
}
const paint = ["#e2a248", "#7abeb0", "#d9784d"];
/** A valve radio, dial lit, a note drifting up now and then; (x, y) is its base. */
function radio(t, x, y) {
  const ink = "#141823";
  line(ink, x + 10, y - 8, x + 14, y - 15);
  box("#c9c2a0", x + 14, y - 15);
  box(ink, x - 1, y - 9, 12, 9);
  box("#6d3a22", x, y - 8, 10, 7);
  box("#a8602f", x, y - 8, 10);
  // Speaker cloth, dial and knob.
  box("#3a2a20", x + 5, y - 6, 4, 4);
  for (let j = 0; j < 4; j += 2) box("#57402c", x + 5 + j, y - 5, 1, 2);
  box("#ffcf6a", x + 1, y - 6, 3, 2);
  glow(x + 2, y - 5, 4, "#ffc24d66");
  box("#e7d7a4", x + 2, y - 3);
  for (let n = 0; n < 2; n++) {
    const f = (t * 6 + n * 0.5) % 1;
    if (f > 0.7) continue;
    const nx = R(x + 5 + 6 * f + 2 * sin(tau * f * 2 + n)),
      ny = R(y - 11 - 22 * f);
    ctx.globalAlpha = 0.9 * (1 - f / 0.7);
    box("#ffe7a8", nx, ny, 2, 2);
    box("#ffe7a8", nx + 1, ny - 4, 1, 4);
    box("#ffe7a8", nx + 1, ny - 4, 2);
    ctx.globalAlpha = 1;
  }
}
function walker(t, i) {
  const f = (t + i / 3 + (view ? 0.18 : 0.115)) % 1;
  const x = R(f * (W + 46) - 23),
    y = path(x);
  const p = f * tau * (view ? R(W / 20) : 24) + i * 2.2 + 1.7;
  const bob = R(abs(sin(p)) * 2);
  const ink = "#08141c",
    steel = "#455560",
    shell = paint[i];
  ctx.save();
  ctx.translate(x, y);
  // Heel strikes alternate. A planted foot travels back relative to the chassis.
  for (const sign of [-1, 1]) {
    const step = sign * cos(p),
      lift = Math.max(0, sign * sin(p));
    const foot = R(5 * step),
      fy = -3 - R(lift * 3);
    line(ink, -1, -9 - bob, foot - 1, fy, 3);
    box(steel, foot, fy - 2, 2, 3);
    box(ink, foot - 1, fy, 6, 3);
    box(shell, foot, fy, 4);
  }
  ctx.translate(0, -bob);
  const head = i === 1 ? -22 : -20;
  beam(t, i, f, head, bob, (offset) => path(x + offset) - y);
  body(shell, R(-cos(p) * 3));
  helmet(t, i, head, shell);
  ctx.restore();
}
// A beam's columns fade with distance: one gradient for the outer light and one for the core.
const beamFill = {};
function beamGradient(color, scale) {
  const g = ctx.createLinearGradient(9, 0, 79, 0);
  for (let j = 1; j <= 70; j += 3) {
    const alpha = 0.66 * scale * (1 - j / 71) ** 1.35;
    g.addColorStop(
      (j - 1) / 70,
      color +
        R(alpha * 255)
          .toString(16)
          .padStart(2, "0"),
    );
  }
  g.addColorStop(1, color + "00");
  return g;
}
function beam(t, i, f, head, bob, groundAt) {
  const tip = head + 4;
  const angle = sin(tau * t * 6 + i * 2) * 0.08 + 0.38;
  // Volumetric beam and a soft pool where it meets the trail: each a stepped outline
  // on whole pixels, filled once, rather than a rectangle per column.
  ctx.save();
  ctx.globalCompositeOperation = "lighter";
  const fade = Math.min(1, f * 32);
  let spot = 12;
  while (spot < 65 && tip - bob + angle * spot < groundAt(8 + spot)) spot++;
  const outer = [],
    inner = [];
  for (let j = 1; j <= 70; j++) {
    const a = R(j * angle),
      r = 1 + R(j * 0.23);
    const x = 8 + j;
    let top = tip + a,
      low = top,
      coreTop = top,
      coreLow = top;
    const hidden = view && j > spot && tip - bob + a - r > groundAt(8 + j) + 2;
    const depth = view ? groundAt(8 + j) + bob - tip - a + 3 : r;
    if (!hidden && depth >= -r) {
      top = tip + a - r;
      low = top + R(r + Math.min(depth, r) + 1);
      const core = R(r * 0.57);
      if (depth >= -core) {
        coreTop = tip + a - core;
        coreLow = coreTop + R(core + Math.min(depth, core) + 1);
      }
    }
    outer.push([x, top, low]);
    inner.push([x, coreTop, coreLow]);
  }
  beamFill.outer ??= beamGradient("#f2c774", 1);
  beamFill.inner ??= beamGradient("#ffe4a5", 0.45);
  ctx.globalAlpha = fade;
  for (const [columns, fill] of [
    [outer, beamFill.outer],
    [inner, beamFill.inner],
  ]) {
    ctx.beginPath();
    for (const [x, top] of columns) {
      ctx.lineTo(x, top);
      ctx.lineTo(x + 1, top);
    }
    for (let k = columns.length - 1; k >= 0; k--) {
      const [x, , low] = columns[k];
      ctx.lineTo(x + 1, low);
      ctx.lineTo(x, low);
    }
    ctx.fillStyle = fill;
    ctx.fill();
  }
  ctx.translate(8 + spot, groundAt(8 + spot) + bob);
  ctx.scale(1, 0.22);
  glow(0, 0, 25, "#ffbf525c");
  ctx.restore();
}
function body(shell, arm) {
  const ink = "#08141c",
    steel = "#455560";
  // Battery pack, torso, shoulder and hand.
  box(ink, -9, -13, 5, 7);
  box(steel, -8, -12, 3, 5);
  box("#f15837", -8, -11, 1, 2);
  box(ink, -6, -14, 12, 9);
  box(shell, -4, -12, 9, 6);
  box("#fff5be", 4, -11, 1, 3);
  box(ink, 1, -10, 2, 2);

  line(ink, -5, -11, arm - 5, -7, 3);
  box(steel, -5, -11, 3, 4);
  box("#b8bca5", arm - 4, -7, 3, 2);
}
function helmet(t, i, head, shell) {
  const ink = "#08141c",
    steel = "#455560",
    tip = head + 4;
  // Rounded helmet with a glass visor, two eyes and an articulated lamp.
  box(ink, -6, head - 2, 12, 12);
  box(ink, -8, head, 16, 8);
  box(shell, -6, head, 13, 8);
  box(shell, -5, head - 1, 10);
  box("#fff1ab", -4, head - 1, 8);
  box("#fff4ad", 5, head, 2);
  box(ink, -2, head + 1, 10, 6);
  if ((t * 8 + i * 0.19) % 1 > 0.045) {
    box("#aeffff", 0, head + 3, 1, 2);
    box("#aeffff", 4, head + 3, 1, 2);
  }
  box(steel, -7, head + 2, 4, 4);
  box("#bcd4c5", -6, head + 3, 2, 2);
  if (i !== 2) {
    line(ink, -4, head - 2, -6, head - 6);
    box(shell, -7, head - 7, 3, 2);
    box("#ffe98c", -6, head - 7);
  } else box("#facd76", -3, head - 3, 5, 2);
  box("#e7a83e", 7, tip - 2, 2, 4);
  box("#fffada", 8, tip - 1, 2, 2);
  glow(9, tip, 9, "#ffd35f99");
}
function layer(draw) {
  ctx.clearRect(0, 0, W, H);
  draw();
  const copy = document.createElement("canvas");
  copy.width = W;
  copy.height = H;
  copy.getContext("2d").drawImage(canvas, 0, 0);
  return copy;
}
const overlook =
  view &&
  paintOverlook(view, {
    ctx,
    box,
    line,
    glow,
    vertical,
    rand,
    pine,
    tower,
    layer,
    stars,
    lights,
  });
const back =
  overlook?.back ??
  layer(() => {
    landscape();
    trail();
  });
const front = overlook?.front ?? layer(foreground);
function render(t) {
  t %= 1;
  ctx.save();
  if (night) {
    ctx.translate(W, 0);
    ctx.scale(-1, 1);
  }
  ctx.drawImage(back, 0, 0);
  for (const [x, y, p] of stars) {
    ctx.globalAlpha = 0.5 + 0.5 * sin(tau * t * 5 + p);
    box("#fff7ca", x - 1, y, 3);
    box("#fff7ca", x, y - 1, 1, 3);
  }
  ctx.globalAlpha = 1;
  if (!view)
    for (let i = 0; i < 32; i++) {
      const y = horizon + 2 + i * 1.5;
      if (y >= path(moonX) - 21) continue;
      box(
        night ? "#fffac052" : "#ffe6af75",
        moonX + 15 * sin(i * 17) + 5 * sin(tau * t * 4 + i),
        y,
        4 + 3 * sin(i + t * tau * 6),
      );
    }
  if (view) {
    overlook.animate(t);
    ctx.save();
    ctx.translate(towerX * 2, 0);
    ctx.scale(-1, 1);
    watchman(t);
    box("#241f19", towerX + 39, roof + 32, 28, 2);
    box("#b77138", towerX + 39, roof + 32, 28);
    for (const x of [40, 52, 65]) box("#241f19", towerX + x, roof + 33, 2, 19);
    ctx.restore();
    // On the rail past the cabin's far wall.
    radio(t, towerX + 40, roof + 32);
  } else {
    glow(towerX - 30, roof - 40, 7, "#ff442299");
    watchman(t);
  }
  if (view?.name === "hollow") {
    drawCrew(t, { ctx, box, line, oval, glow, body, helmet, beam }, W, (x) =>
      path(W - x),
    );
  } else {
    if (view) {
      ctx.save();
      ctx.translate(W, 0);
      ctx.scale(-1, 1);
    }
    for (let i = 0; i < 3; i++) walker(t, i);
    if (view) ctx.restore();
  }
  ctx.drawImage(front, 0, 0);
  for (const [x, y, p] of lights) {
    const u = x + sin(p + t * tau * 2) * 5,
      v = y + cos(p + t * tau * 3) * 3;
    ctx.globalAlpha = 0.45 + 0.4 * sin(p + t * tau * 5);
    // Halo, cross and point: a few flat rectangles are cheaper than a soft sprite.
    const fx = R(u),
      fy = R(v);
    box("#d3f2512c", fx - 2, fy - 1, 5, 3);
    box("#d3f2512c", fx - 1, fy - 2, 3, 5);
    box("#d3f25158", fx - 1, fy - 1, 3, 3);
    box("#fff584", fx, fy);
  }
  ctx.restore();
}
window.renderFrame = render;
render(0);
if (!params.has("still")) {
  const fps = view?.name === "hollow" ? 24 : 16;
  let last = -1;
  let shown = true;
  let running = false;
  function tick(ms) {
    running = shown;
    if (!shown) return;
    const frame = floor((ms * fps) / 1000) % (24 * fps);
    if (frame !== last) render(frame / (24 * fps));
    last = frame;
    requestAnimationFrame(tick);
  }
  // Scrolled out of view behind a page, the scene stops drawing until it is back. An
  // observer inside a frame measures the frame's own viewport, so watch the <iframe>
  // from the page that holds it (same origin; frameElement is null otherwise).
  const host = window.frameElement;
  const Observer =
    host?.ownerDocument.defaultView.IntersectionObserver ??
    IntersectionObserver;
  new Observer(([entry]) => {
    shown = entry?.isIntersecting ?? true;
    if (shown && !running) requestAnimationFrame(tick);
  }).observe(host ?? canvas);
  requestAnimationFrame(tick);
}
