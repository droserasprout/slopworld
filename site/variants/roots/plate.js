// Draw the specimen in plate coordinates. Keep the stippling stable across reloads.
const moss = document.querySelector(".moss");
let seed = 347;
function random() {
  seed = (seed * 16807) % 2147483647;
  return seed / 2147483647;
}
const point = (x, y) => x.toFixed(2) + " " + y.toFixed(2);
let print = "";
function line(d, color, width = 1, fill = "none") {
  print += `<path d="${d}" stroke="${color}" fill="${fill}" stroke-width="${width}"/>`;
}
function dot(x, y, r, fill) {
  print += `<circle cx="${x}" cy="${y}" r="${r}" fill="${fill}"/>`;
}
print +=
  '<g fill="none" stroke="#97993f66" stroke-width=".8"><circle cx="275" cy="192" r="155" stroke-dasharray="1 5"/><path d="M105 192A170 170 0 0 1 445 192M275 8V34M267 22H283M92 192H119M105 184V200M431 192H458M445 184V200"/></g>';
for (let i = 0; i < 170; i++) {
  const x = 275 + (random() - 0.5) * 484;
  const y = 36 + random() * 295;
  if (i % 14 === 0) line(`M${point(x - 4, y)}h8m-4 -4v8`, "#c3c65a99", 0.9);
  else dot(x, y, random() * 1.45, "#dcc465aa");
}

// Each tapered leaf has an engraved midrib and oblique vein lines.
function leaf(x, y, angle, length, width, tone, shade) {
  print += `<g transform="translate(${point(x, y)}) rotate(${angle}) scale(${length / 50} ${width / 10})">`;
  line("M0 0Q12 -16 50 -6Q18 12 0 0Z", tone, 0.85, shade);
  line("M0 0Q24 -4 50 -6", tone, 0.85);
  for (let i = 5; i < 37; i += 3) {
    const h = Math.sin((i / 43) * Math.PI);
    line(`M${point(i + 6, -i * 0.13 - 5.3 * h)}L${point(i, -i * 0.13)}l6 ${4 * h}`, tone, 0.56);
  }
  print += "</g>";
}
function frond(x, y, cx, cy, tx, ty, count, size, tone, shade) {
  const stem = `M${x} ${y}Q${cx} ${cy} ${tx} ${ty}`;
  line(stem, shade, 4);
  line(stem, tone, 1.4);
  for (let i = 0; i < count; i++) {
    const t = 0.09 + (0.89 * i) / count,
      s = 1 - t;
    const px = s * s * x + 2 * t * s * cx + t * t * tx,
      py = s * s * y + 2 * t * s * cy + t * t * ty;
    const angle = (Math.atan2(s * (cy - y) + t * (ty - cy), s * (cx - x) + t * (tx - cx)) * 180) / Math.PI;
    const l = size * (0.33 + 0.76 * Math.sin(Math.PI * t)) * (0.9 + 0.2 * random());
    const side = i % 2 ? 1 : -1;
    leaf(px, py, angle + side * (65 - 38 * t + 10 * random()), l, l * 0.31, tone, shade);
    if (i === count - 1) leaf(px, py, angle, l * 1.3, l * 0.36, tone, shade);
  }
}
for (let i = 0; i < 90; i++) {
  const dx = random() - 0.5;
  line(
    `M${point(275 + dx * 260, 349)}q${point(dx * 120, -random() * 85)} ${point(dx * 220, -random() * 128 - 8)}`,
    "#88944a",
    0.65,
  );
}
// Sporophytes bend under the weight of the capsules.
for (const [x, y, bend, tilt] of [
  [145, 131, 130, -45],
  [208, 66, 171, -35],
  [325, 47, 343, 29],
  [399, 106, 403, 48],
  [437, 164, 467, 53],
  [102, 215, 126, -62],
  [365, 144, 349, 32],
]) {
  line(`M275 345 Q${bend} ${y + 68} ${x} ${y}`, "#dcc465", 1.25);
  print += `<g transform="translate(${x} ${y}) rotate(${tilt})">`;
  line("M0 0C-10 -10 -7 -22 0 -28C9 -22 8 -8 0 0Z", "#e2cc71", 1.1, "#696328");
  line("M-4 -7Q-7 -17 0 -28Q6 -17 2 -5M0 -28Q-3 -14 0 0M-4 -24L4 -24", "#f0cf6a", 1);
  print += "</g>";
}
const deep = ["#99ae60", "#29371d"],
  light = ["#d4d978", "#4c5c28"],
  sage = ["#aac576", "#354923"];
frond(253, 345, 245, 192, 116, 176, 32, 41, ...deep);
frond(305, 346, 325, 171, 461, 205, 32, 44, ...sage);
frond(289, 344, 230, 165, 355, 92, 34, 49, ...deep);
frond(272, 346, 267, 178, 179, 106, 34, 42, ...sage);
frond(265, 345, 319, 209, 261, 65, 40, 50, ...light);
frond(305, 345, 317, 222, 408, 171, 28, 39, ...light);
frond(212, 348, 159, 254, 65, 270, 27, 34, ...sage);
frond(336, 349, 397, 262, 509, 259, 27, 34, ...deep);
frond(280, 346, 229, 239, 158, 236, 23, 34, ...light);
for (let i = 0; i < 19; i++) {
  const dx = (i - 9) * 18;
  const h = 35 + random() * 64;
  frond(
    275 + dx * 0.79,
    351,
    275 + dx,
    330 - h * 0.5,
    275 + dx * 1.28 + random() * 34 - 17,
    344 - h,
    13,
    17 + random() * 10,
    ...[deep, sage, light][i % 3],
  );
}
for (let i = 0; i < 580; i++) {
  const dx = random() * 456 - 228;
  dot(
    275 + dx,
    352 - random() * 22 * (1 - Math.abs(dx / 228)),
    random() * 2.3,
    ["#aaa952", "#313821", "#868d41", "#16170e"][i % 4],
  );
}
moss.innerHTML = print;

// The lower plate follows the actual column centers, including the three-column phone layout.
const roots = document.querySelector(".roots");
const buttons = [...document.querySelectorAll(".scenes button")];
function drawRoots() {
  const { width: w, height: h, left } = roots.getBoundingClientRect();
  const origin = moss.getBoundingClientRect();
  const center = origin.left - left + origin.width / 2;
  const columns = buttons[3].offsetTop === buttons[0].offsetTop ? 6 : 3;
  const active = buttons.findIndex((button) => button.matches("[aria-pressed=true]")) % columns;
  print = "";
  seed = 57;
  buttons.slice(0, columns).forEach((button, i) => {
    const x = button.offsetLeft + button.offsetWidth / 2;
    const start = center + (i - (columns - 1) / 2) * w * 0.044;
    const dx = x - start,
      y = h * (0.22 + 0.08 * i);
    const d = `M${start} 0C${start} ${y} ${start + dx * 0.42} ${y * 0.78} ${start + dx * 0.54} ${y + 6}S${x} ${h * 0.42} ${x} ${h}`;
    line(d, i === active ? "#c3c65a" : "#858949", i === active ? 1.7 : 1.15);
    if (columns === 3) {
      const selected = buttons[i + 3].matches("[aria-pressed=true]");
      line(`M${x} ${h + 40}v10`, selected ? "#c3c65a" : "#858949", 1.4);
    }
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", d);
    for (let j = 0; j < 10; j++) {
      const { x: a, y: b } = path.getPointAtLength(path.getTotalLength() * random() * 0.83);
      const u = (dx < 0 ? -1 : 1) * (9 + random() * w * 0.05),
        v = (j % 3 ? 1 : -1) * Math.min(12 + random() * 18, b, h - b);
      line(
        `M${a} ${b}q${point(u * 0.25, v)} ${point(u, v)}m${point(-u * 0.5, -v * 0.12)}l${point(u * 0.28, v * 0.44)}`,
        "#95985499",
        0.8,
      );
    }
  });
  roots.innerHTML = print;
}
new ResizeObserver(drawRoots).observe(document.querySelector(".plate"));
