// Lookout's original 168-pixel skyline, with extra room below for the patrol.
// The characters use a finer grid than the landscape.
export const overlooks = [
  {
    name: "ridge",
    title: "Last light",
    w: 600,
    h: 168,
    x: 458,
    dy: 0,
    ground: (x) =>
      155 - (9 * x) / 600 + 2 * Math.cos(x / 41) + Math.sin(x / 16),
  },
  {
    name: "hollow",
    title: "Firefly hollow",
    w: 456,
    h: 196,
    x: 331,
    dy: 6,
    ground: (x) =>
      182 - (26 * x) / 456 + 5 * Math.cos(x / 48) + 2 * Math.sin(x / 18),
  },
  {
    name: "crossing",
    title: "Timber crossing",
    w: 384,
    h: 216,
    x: 285,
    dy: 13,
    ground: (x) => 172 - 0.04 * x,
  },
];

export function paintOverlook(view, brush) {
  const {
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
  } = brush;
  const { w, h, x: tx, dy, ground } = view;
  const hollow = view.name === "hollow",
    bridge = view.name === "crossing";
  const moon = view.moon ?? tx - Math.min(0.17 * w, 105);
  const dark = "#101a14",
    tree = "#17251e";
  const tau = 2 * Math.PI;
  const water = [];
  function sky() {
    ctx.save();
    ctx.translate(0, dy);
    box(
      vertical(0, 117, ["#121e20", "#273d3d", "#6d7760", "#de9c61", "#ffcf7f"]),
      0,
      -dy,
      w,
      h,
    );
    for (let i = 0; i < w / 3; i++) {
      const x = rand() * w,
        y = rand() * 61;
      if (y < 29 && x > w * 0.62) continue;
      box("#ffe6ab99", x, y);
      if (rand() < 0.09) {
        box("#fff0bf77", x - 1, y, 3);
        box("#fff0bf77", x, y - 1, 1, 3);
        stars.push([2 * x, 2 * (y + dy), rand() * tau]);
      }
    }
    glow(moon, 45, 24, "#ffd08455");
    for (let y = -8; y <= 8; y++)
      for (let x = -8; x <= 8; x++)
        if (x * x + y * y <= 66 && (x - 4) ** 2 + (y + 3) ** 2 > 57)
          box("#ffedb6", moon + x, 45 + y);
    for (let i = 0; i < w / 4; i++) {
      const x = rand() * w,
        y = 54 + rand() * 49;
      for (let j = 0; j < 4; j++)
        box(
          y < 70 ? "#ffe39a16" : "#ffdf9333",
          x + rand() * 21,
          y + j,
          rand() * 34,
        );
    }
    for (let l = 0; l < 3; l++) {
      const color = ["#978064", "#626553", "#384b41"][l];
      let noise = 0;
      for (let x = 0; x < w; x++) {
        noise = noise * 0.94 + rand() * 2 - 1;
        const k = x - tx + l * 62;
        const y = Math.round(
          88 + 16 * l + 12 * Math.cos(k / 29) + 5 * Math.sin(k / 10) + noise,
        );
        box(color, x, y, 1, h - y);
        if (Math.sin(k / 29) > 0) box("#ffdc942b", x, y, 1, rand() * 7);
        if (l > 0 && rand() < 0.65) box(color, x, y - rand() * l * 3, 1, 8);
      }
      box(
        vertical(81 + l * 16, 119 + l * 16, [
          "#ffe3a100",
          hollow ? "#ffedb698" : "#ffe3a166",
        ]),
        0,
        74,
        w,
        h,
      );
    }
    for (let x = 0; x < w; x += 4)
      pine(
        x,
        161,
        17 + 12 * Math.cos(x / 25) + rand() * 24,
        "#293e33",
        "#545b37",
      );
    if (hollow) {
      // Low cloud between the two ranks of trees.
      box(vertical(104, 168, ["#b4c69800", "#b4c698aa"]), 0, 104, w, 70);
      for (let i = 0; i < 230; i++) {
        const x = rand() * w;
        box(
          "#f8e6ae14",
          x,
          134 + Math.sin(x / 50) * 7 + rand() * 18,
          rand() * 47,
        );
      }
    }
    if (hollow) {
      // Scattered windows along a far ridge.
      for (let i = 0; i < 18; i++) {
        const x = 124 + rand() * 93,
          y = 126 + Math.sin(x / 22) * 8 + rand() * 2;
        box("#354138", x, y, 3, 2);
        box("#ffe2a0", x + 1, y);
        glow(x + 1, y, 4, "#f9b54554");
      }
    }
    ctx.restore();
  }
  function spur() {
    for (let x = 0; x < w; x++) {
      const y =
        Math.min(161, 139 + Math.abs(x - tx) * 0.26) +
        Math.sin(x / 8) * 2 +
        rand() * 3 +
        dy;
      box(tree, x, y, 1, h - y);
      if (Math.abs(x - tx) > 24 && rand() < 0.12)
        pine(x, y + 6, 9 + rand() * 39, tree, "#575336");
    }
    for (let x = 0; x < w; x += 4 + rand() * 5) {
      if (Math.abs(x - tx) < 27) continue;
      const size =
        8 + rand() * 22 + Math.max(0, Math.cos((4 * x) / w + 1)) * 27;
      pine(x, ground(x) + 1, size, dark, "#475334");
    }
    for (const [offset, height] of [
      [12, 92],
      [31, 68],
      [48, 48],
    ])
      pine(w - offset, ground(w - offset) + 16, height, dark, "#36412b");
    for (let x = 0; x < w * 0.28; x += 6 + rand() * 8)
      pine(
        x,
        ground(x) + 12,
        30 + (hollow ? 135 : 90) * Math.exp(-x / 47) * (0.7 + rand() * 0.5),
        dark,
        "#394231",
      );
    // Preserve Lookout's dark negative space at left without obscuring the walking lights.
    const shade = ctx.createLinearGradient(0, 0, w, 0);
    shade.addColorStop(0, "#101810e6");
    shade.addColorStop(0.32, hollow ? "#10181054" : "#101810ac");
    shade.addColorStop(0.67, "#10181000");
    box(shade, 0, 0, w, h);
  }
  function banks() {
    for (let x = 0; x < w; x++) {
      const y = ground(x);
      box("#101b15", x, y - 3 - rand() * 3, 1, h - y + 8);
      box("#343525", x, y - 2, 1, 5);
      for (let j = 0; j < 3; j++)
        box(
          rand() < 0.5 ? "#635539" : "#1d281a",
          x,
          y - 2 + rand() * 4,
          rand() * 3,
        );
      const size = rand() * 7;
      line("#273722", x, y - 3, x - 1, y - 3 - size);
      if (rand() < 0.34) box("#7f773b", x - 1, y - 3 - size);
    }
  }
  function crossing() {
    // The trestle continues beneath the walkway, down into its reflection.
    box(
      vertical(156, 216, ["#5c644d", "#243b33", "#0e1d1c"]),
      47,
      156,
      206,
      65,
    );
    for (let i = 0; i < 520; i++) {
      const x = 47 + rand() * 198,
        y = 156 + rand() * 60;
      box(rand() < 0.5 ? "#101c1c66" : "#ffde9322", x, y, 1 + rand() * 8);
      if (Math.abs(x - 181) < 13 + rand() * 17)
        water.push([x, y, rand() * tau]);
    }
    for (let x = 47; x <= 253; x++) {
      const y = ground(x);
      const edge = Math.min(x - 47, 253 - x);
      if (edge < 24 + rand() * 3) {
        const start = 151 + edge * 1.9;
        box(tree, x, start, 1, 80);
        for (let j = 0; j < 4; j++)
          box("#12231d", x - rand() * 6, start + rand() * 12, rand() * 11);
      }
      box("#201e16", x, y, 1, 4);
      box("#786143", x, y);
      box("#27251c", x, y - 6);
    }
    for (let i = 0; i < 45; i++) {
      const x = rand() * 206 + 46;
      box("#1b3028", x, 156 - rand() * 5, rand() * 7, 2 + rand() * 4);
    }
    for (let x = 61; x < 254; x += 16) {
      const y = ground(x);
      box("#221f16", x, y - 8, 1, 10);
      if ((x - 61) % 32 === 0) {
        box("#181c16", x, y + 2, 3, 22);
        box("#746042", x + 2, y + 3, 1, 19);
        for (const s of [-1, 1])
          line("#161c15", x, y + 15, x + 13 * s, y + 3, 2);
        for (let j = 0; j < 13; j++)
          box("#0c1f1aac", x + rand() * 3 - 2, y + 24 + 2 * j, rand() * 5);
      }
    }
  }
  function frame() {
    for (const edge of [0, w]) {
      const sign = edge ? -1 : 1;
      pine(edge, ground(edge) + 32, h * 0.83, "#09140e", "#2d3a20");
      pine(edge + sign * 14, h + 12, 80, "#0c1611", "#283523");
    }
    for (let x = 0; x < w; x += 1 + rand() * 2) {
      const d = Math.min(x, w - x);
      const len = rand() * (hollow ? 19 : 9) + 22 * Math.exp(-d / 35);
      line("#0b150f", x, h, x + 2, h - len, 2);
    }
    if (hollow) {
      for (const x of [34, 108, 231, w - 40])
        pine(x, h + 25, 58 + rand() * 64, "#09150e", "#303c24");
    }
    for (let x = 0; x < w; x += 5 + rand() * 8) {
      const y = ground(x);
      if (bridge && x > 55 && x < 244) continue;
      pine(x, h + 12, 10 + rand() * (h - y + 3), "#0b150f", "#273623");
    }
    box(vertical(h - 15, h, ["#10181000", "#101810b0"]), 0, h - 15, w, 15);
  }
  const back = layer(() => {
    ctx.save();
    ctx.scale(2, 2);
    sky();
    ctx.restore();
    tower();
    ctx.save();
    ctx.scale(2, 2);
    spur();
    banks();
    if (bridge) crossing();
    ctx.restore();
    for (let i = 0; i < w / (hollow ? 3 : 6); i++) {
      const x = rand() * w;
      if (bridge && x > 70 && x < 230) continue;
      lights.push([x * 2, (ground(x) - rand() * 22 - 4) * 2, rand() * tau]);
    }
  });
  const front = layer(() => {
    ctx.save();
    ctx.scale(2, 2);
    frame();
    ctx.restore();
  });
  function animate(t) {
    // The beacon tops the cabin that tower() raises for the watchman.
    glow(tx * 2 + 20, 2 * (22 + dy), 12, "#ff56208a");
    if (hollow) {
      // A small flock crosses the band of light and disappears into the dark firs.
      for (const [dx, dy, phase] of [
        [0, 0, 0],
        [13, 5, 0.7],
        [24, 8, 2],
        [17, -4, 3],
        [33, -8, 4],
      ]) {
        const x = w * 1.5 - t * w * 1.42 + dx,
          y = 153 + dy + 7 * Math.sin(t * tau + phase * 0.3);
        ctx.globalAlpha = Math.max(
          0,
          Math.min(0.72, (x - 80) / 95, (w * 1.25 - x) / 75),
        );
        // Bursts of quick wingbeats, then a glide on level wings.
        const flapping = (t * 10 + phase * 0.23) % 1 < 0.45;
        const flap = flapping
          ? Math.round(2 * Math.sin(t * tau * 96 + phase))
          : 0;
        line("#1c2b26", x - 3, y + flap, x, y + 1);
        line("#1c2b26", x, y + 1, x + 3, y + flap);
      }
    }
    if (bridge)
      for (const [x, y, p] of water) {
        ctx.globalAlpha = 0.35 + 0.32 * Math.sin(p + t * tau * 5);
        box(
          "#ffda8b",
          x * 2 + 4 * Math.sin(t * tau * 2 + p),
          y * 2,
          2 + 5 * Math.cos(t * tau * 3 + p),
        );
      }
    ctx.globalAlpha = 1;
  }
  return { back, front, animate };
}
