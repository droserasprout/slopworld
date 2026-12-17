// Work in integer pixels so silhouettes and their reflections share the same grid.
const canvas = document.querySelector("canvas");
const ctx = canvas.getContext("2d");
const still = matchMedia("(prefers-reduced-motion: reduce)");
let timer;

function harbor() {
  clearInterval(timer);
  const small = canvas.clientWidth <= 700;
  const w = (canvas.width = Math.round(canvas.clientWidth / (small ? 1.45 : 2)));
  const h = (canvas.height = Math.round(canvas.clientHeight / (small ? 1.45 : 2)));
  const water = h - 44;
  let seed = 214;
  const rand = (n) => Math.floor(((seed = (seed * 16807) % 2147483647) / 2147483647) * n);
  function rect(x, y, width, height, color) {
    ctx.fillStyle = color;
    ctx.fillRect(Math.floor(x), Math.floor(y), width, height);
  }
  function line(x, y, X, Y, c, size = 1) {
    const n = Math.max(Math.abs(x - X), Math.abs(y - Y));
    for (let i = 0; i <= n; i++) rect(x + ((X - x) * i) / n, y + ((Y - y) * i) / n, size, size, c);
  }
  function disk(x, y, r, c) {
    for (let i = -r; i <= r; i++) {
      const d = Math.floor(Math.sqrt(r * r - i * i));
      rect(x - d, y + i, 2 * d + 1, 1, c);
    }
  }
  function light(x, y, c = "#ffda77") {
    disk(x, y, 5, c + "0e");
    disk(x, y, 2, c + "37");
    rect(x, y, 1, 1, c);
  }
  const dark = "#101914",
    steel = "#253830",
    rim = "#627359",
    gold = "#c69b4e";
  const sky = ctx.createLinearGradient(0, 0, 0, water);
  sky.addColorStop(0, "#101710");
  sky.addColorStop(0.58, "#1a2b23");
  sky.addColorStop(0.82, "#385547");
  sky.addColorStop(1, "#a5a560");
  rect(0, 0, w, h, sky);
  for (let i = 0; i < w / 2; i++) {
    const x = rand(w),
      y = rand(water);
    if (Math.abs(x - w / 2) < w * 0.28 && y > 38 && y < water - 45) continue;
    rect(x, y, 1, 1, ["#efeed892", "#c3c65a55", "#8abfaa65"][rand(3)]);
    if (!rand(32)) {
      rect(x - 1, y, 3, 1, "#efeed878");
      rect(x, y - 1, 1, 3, "#efeed878");
    }
  }
  const mx = Math.floor(w * (small ? 0.76 : w < 450 ? 0.89 : 0.853)),
    my = small ? water - 70 : Math.round(water * 0.39);
  const r = small ? 13 : Math.min(22, Math.floor(w / 35));
  for (let i = 6; i > 0; i--) disk(mx, my, r + 2 * i * i, "#ffec8710");
  disk(mx, my, r, "#fff4ba");
  for (let i = 0; i < 18; i++) {
    const x = rand(r * 2) - r,
      y = rand(r * 2) - r;
    if (x * x + y * y < (r - 3) ** 2) disk(mx + x, my + y, rand(3) + 1, "#e1cd834f");
  }
  for (let i = 0; i < w / 15; i++) {
    const x = rand(w),
      y = water - 18 - rand(66);
    if (Math.abs(x - w / 2) < w * 0.29 && y < water - 42) continue;
    const c = rand(2) ? "#97af7b22" : "#101f1c33";
    rect(x - 22, y, rand(42) + 12, 2, c);
    rect(x - 12, y - 2, rand(18) + 6, 2, c);
    rect(x - 30, y + 4, rand(35), 1, c);
  }
  // Mountain ridges, then two layers of waterfront windows.
  for (let j = 0; j < 2; j++) {
    let rough = 0;
    for (let x = 0; x < w; x++) {
      rough = rough * 0.88 + rand(3) - 1;
      const height = Math.round(24 - j * 9 + 5 * Math.sin(x / 32 + j * 2) + 4 * Math.sin(x / 13) + rough);
      rect(x, water - height, 1, height, j ? "#344b3e" : "#526b53");
    }
  }
  for (let j = 0; j < 2; j++) {
    for (let x = 0; x < w; ) {
      const width = 4 + rand(13),
        y = water - 4 - rand(j ? 12 : 22);
      const c = j ? "#1b3029" : "#2d4237";
      rect(x, y, width, water - y, c);
      rect(x + 1, y - 2, rand(width - 1), 2, c);
      if (!rand(6)) {
        rect(x + 2, y - 9, 1, 10, c);
        light(x + 2, y - 9, "#f19362");
      }
      for (let a = x + 1; a < x + width - 1; a += 3)
        for (let b = y + 2; b < water; b += 3)
          if (!rand(4)) rect(a, b, 2, 1, ["#d8b862", "#96ae84", "#77865c"][rand(3)]);
      x += width;
    }
  }
  for (let x = 0; x < w; x += rand(16) + 5) light(x, water - 2);
  rect(0, water, w, 5, "#253c31");
  for (let x = 0; x < w; x += rand(7) + 1) rect(x, water + rand(5), rand(6) + 1, 1, "#96ae8459");
  function cargo(x, y, width, height, k) {
    const color = ["#a04f37", "#64784c", "#b78039", "#426766", "#715241"][k % 5];
    rect(x, y, width, height, color);
    rect(x, y, width, 1, "#f0cf6a72");
    for (let a = x + 2; a < x + width; a += 3) rect(a, y + 2, 1, height - 3, "#0b19175c");
    rect(x, y + height - 1, width, 1, dark);
    rect(x, y, 2, height, "#10191466");
  }
  function ship(x, y, n) {
    const length = n * 14 + 34;
    for (let i = 0; i < 9; i++) rect(x + i, y - 9 + i, length - i * 2, 1, i < 6 ? dark : "#793e2b");
    rect(x, y - 9, length, 1, rim);
    for (let a = 0; a < n; a++)
      for (let b = 0; b < (a === n - 1 ? 1 : 2); b++) cargo(x + 22 + a * 14, y - 15 - b * 6, 13, 6, rand(5));
    rect(x + 6, y - 24, 13, 15, steel);
    rect(x + 4, y - 24, 17, 4, "#b4ad75");
    rect(x + 4, y - 25, 17, 1, dark);
    rect(x + 9, y - 33, 1, 9, dark);
    rect(x + 6, y - 29, 7, 1, dark);
    rect(x + 3, y - 18, 4, 9, dark);
    for (let a = 6; a < 20; a += 3) rect(x + a, y - 23, 2, 2, "#ffe48c");
    for (let a = 8; a < length - 6; a += 10) rect(x + a, y - 6, 2, 1, "#cbb067");
    light(x + 9, y - 33, "#ff7964");
    light(x + 19, y - 22);
    light(x + length - 4, y - 10);
  }
  if (!small && w > 480) ship(Math.floor(w * 0.29), water, 2);
  ship(Math.floor(w * (w < 481 ? 0.5 : 0.58)) - (small ? 38 : 56), water + 4, small ? 3 : 6);

  function crane(x, y, height, reach) {
    const top = y - height,
      boom = top + Math.round(height * 0.34);
    const ink = "#17221b",
      rust = "#91663a";
    for (const side of [-1, 1]) {
      const foot = x + side * 17;
      line(foot, y, x + side * 4, boom, ink, 5);
      line(foot + 1, y, x + side * 4 + 1, boom, rust, 2);
      rect(foot - 2, y - 4, 10, 5, ink);
      line(x + side * 4, boom, x, top, ink, 2);
    }
    line(x - 11, y - 12, x + 12, boom + 12, ink, 2);
    line(x + 15, y - 12, x - 8, boom + 12, ink, 2);
    rect(x - 10, boom + 10, 26, 4, ink);
    rect(x - 8, boom + 10, 24, 1, gold);
    line(x, top, x - 25, boom, ink);
    line(x, top, x + reach, boom, ink);
    line(x, top + 3, x + reach - 18, boom, ink);
    rect(x - 27, boom, reach + 30, 7, ink);
    for (let a = x - 27; a < x + reach - 4; a += 6) {
      line(a, boom + 1, a + 3, boom + 5, rust);
      line(a + 3, boom + 5, a + 6, boom + 1, rust);
    }
    rect(x - 27, boom, reach + 30, 1, gold);
    rect(x - 25, boom + 6, 15, 7, steel);
    rect(x - 24, boom + 7, 12, 3, rust);
    rect(x + 6, boom + 6, 8, 8, ink);
    rect(x + 8, boom + 7, 5, 3, "#ffda77");
    const hook = x + reach - 9;
    rect(hook - 3, boom + 6, 7, 3, rust);
    for (const d of [-2, 2]) rect(hook + d, boom + 9, 1, 17, ink);
    line(hook - 2, boom + 26, hook - 8, boom + 31, ink);
    line(hook + 2, boom + 26, hook + 8, boom + 31, ink);
    cargo(hook - 9, boom + 31, 19, 8, 2);
    light(x, top, "#ff7361");
    light(x + reach, boom);
    light(x + 10, boom + 8);
  }
  function dock(width) {
    rect(0, water - 4, width, 9, dark);
    rect(0, water - 4, width, 1, rim);
    for (let x = 4; x < width; x += 10) rect(x, water + 3, 4, 6, dark);
    for (let x = 0; x < width; x += 20) light(x, water - 2);
  }
  const edge = Math.floor(w * 0.19);
  dock(edge);
  if (!small && w > 500) crane(edge - 28, water - 5, 75, 54);
  crane(Math.floor(w * 0.062), water - 5, small ? 74 : 110, Math.min(74, Math.floor(w * 0.125) + 12));
  for (let x = -5; x < edge - 14; x += 19)
    for (let j = 0; j <= rand(3); j++) cargo(x, water - 12 - j * 8, 18, 8, rand(5));
  ctx.save();
  ctx.translate(w, 0);
  ctx.scale(-1, 1);
  dock(edge);
  crane(Math.floor(w * 0.078), water - 5, small ? 60 : 77, small ? 33 : 54);
  for (let x = 0; x < edge - 12; x += 19)
    for (let j = 0; j <= rand(4); j++) cargo(x, water - 12 - j * 8, 18, 8, rand(5));
  ctx.restore();

  const surface = water + 5;
  const waves = Array.from({ length: w }, () => [rand(w), rand(39), rand(11) + 1, rand(4)]);
  function tide() {
    const t = performance.now() / 740;
    rect(0, surface, w, 39, "#152921");
    ctx.globalAlpha = 0.43;
    for (let i = 0; i < 39; i++) {
      const shift = Math.round(Math.sin(i * 12 + t) * i * 0.14 + Math.sin(i * 4 + t) * 2);
      ctx.drawImage(canvas, 0, surface - i - 1, w, 1, shift, surface + i, w, 1);
    }
    ctx.globalAlpha = 1;
    for (const [x, y, len, k] of waves) {
      const dx = Math.round(Math.sin(t + x) * 3);
      rect(x + dx, surface + y, len, 1, ["#10201b", "#6b9f8c47", "#101b17", "#6b9f8c26"][k]);
      if (Math.abs(x - mx) < 12 + y * 0.36 && k === 2) rect(x + dx, surface + y, len, 1, "#ffe788a8");
    }
    for (const x of [edge - 4, w - edge + 4, Math.floor(w * 0.5)]) {
      for (let i = 0; i < 12; i++) {
        const dx = Math.round(Math.sin(t + i * 17) * (2 + i * 0.47));
        rect(x + dx, surface + i * 2, 2 + (i % 5), 1, "rgba(255,195,95," + (0.72 - i * 0.05) + ")");
      }
    }
    for (let i = 0; i < 12; i++) rect(0, h - 12 + i, w, 1, "rgba(22,23,14," + i / 12 + ")");
  }
  tide();
  if (!still.matches) timer = setInterval(tide, 130);
}
new ResizeObserver(harbor).observe(canvas);
still.addEventListener("change", harbor);
