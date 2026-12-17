// A repeatable print. Coordinates are in a 1440 by 650 landscape.
const canvas = document.querySelector("canvas");
const ink = canvas.getContext("2d", { alpha: false });
function printShore() {
  const w = canvas.clientWidth,
    h = canvas.clientHeight;
  const density = Math.min(devicePixelRatio, 2);
  canvas.width = w * density;
  canvas.height = h * density;
  const mobile = w <= 740;
  const sx = w / (mobile ? 800 : 1440);
  const sy = mobile ? sx : h / 650;
  ink.scale(density, density);
  ink.fillStyle = "#16170e";
  ink.fillRect(0, 0, w, h);
  ink.translate(mobile ? -640 * sx : 0, h - 650 * sy);
  ink.scale(sx, sy);
  let seed = 117;
  const random = () => (seed = (seed * 16807) % 2147483647) / 2147483647;
  const moon = 1090;
  function wash(y, end, colors) {
    const gradient = ink.createLinearGradient(0, y, 0, end);
    colors.forEach((color, i) => gradient.addColorStop(i / (colors.length - 1), color));
    return gradient;
  }
  function oval(x, y, rx, ry, color) {
    ink.fillStyle = color;
    ink.beginPath();
    ink.ellipse(x, y, rx, ry, 0, 0, Math.PI * 2);
    ink.fill();
  }
  ink.fillStyle = wash(0, 440, ["#16170e", "#353b29", "#7a7c50", "#c0ad68"]);
  ink.fillRect(0, 0, 1440, 440);
  const glow = ink.createRadialGradient(moon, 221, 60, moon, 221, 320);
  glow.addColorStop(0, "#ffdb7666");
  glow.addColorStop(1, "#ffd76b00");
  ink.fillStyle = glow;
  ink.fillRect(0, 0, 1440, 440);
  for (let i = 0; i < 175; i++) oval(random() * 1440, random() * 245, random() * 1.3, 0.9, "#f0e8c888");
  oval(moon, 221, 83, (83 * sx) / sy, wash(145, 300, ["#fff2ba", "#f3cf75"]));
  for (const [x, y] of [
    [970, 252],
    [1220, 190],
    [900, 277],
    [1300, 220],
    [1060, 315],
  ]) {
    for (let i = 0; i < 17; i++)
      oval(x + random() * 120 - 60, y - random() ** 3 * 21, random() * 105, random() * 2, "#efe0a52b");
  }
  const dark = "#16190f";
  for (const [x, y, s] of [
    [898, 198, 1],
    [934, 179, 0.65],
    [868, 228, 0.48],
    [923, 213, 0.55],
    [855, 213, 0.68],
  ]) {
    ink.save();
    ink.translate(x, y);
    ink.scale(s, s);
    ink.fillStyle = dark;
    ink.fill(new Path2D("M-17 -8 Q-5 -7 0 0 Q4 -7 16 -5 Q4 -4 0 5 Q-6 -4 -17 -8"));
    ink.restore();
  }

  function pine(x, y, size, color) {
    ink.fillStyle = color;
    ink.fillRect(x - size * 0.021, y - size, size * 0.042, size + 2);
    for (let j = 0; j < 22; j++) {
      const t = random() * 0.88;
      const dx = (random() - 0.5) * size * (0.13 + t * 0.5);
      const top = y - size + t * size;
      ink.beginPath();
      ink.moveTo(x, top - size * 0.1);
      ink.lineTo(x + dx, top + Math.abs(dx) * 0.55);
      ink.lineTo(x, top + size * 0.05);
      ink.fill();
    }
  }
  function ridge(points, base, color, trees = 0) {
    const path = new Path2D();
    path.moveTo(points[0][0], base);
    for (let i = 1; i < points.length; i++) {
      const [a, b] = points[i - 1],
        [c, d] = points[i];
      for (let x = a; x < c; x++) {
        const t = (x - a) / (c - a);
        const rough =
          6 * Math.sin(x * 0.059) + 3 * Math.sin(x * 0.144) + 1.5 * Math.sin(x * 0.45) + random() * 2;
        const y = b + (d - b) * t + rough * Math.min(1, 4 * t, 4 - 4 * t);
        path.lineTo(x, y);
        if (trees && random() < 0.44) pine(x, y, random() * trees * Math.min(1, (base - y) / 60), color);
      }
    }
    path.lineTo(points.at(-1)[0], base);
    ink.fillStyle = color;
    ink.fill(path);
  }
  ridge(
    [
      [0, 300],
      [615, 220],
      [725, 258],
      [830, 324],
      [914, 299],
      [1010, 348],
      [1124, 289],
      [1150, 300],
      [1280, 245],
      [1440, 270],
    ],
    440,
    wash(260, 430, ["#555c3d", "#aa9d60"]),
  );
  ridge(
    [
      [0, 260],
      [660, 300],
      [795, 364],
      [957, 334],
      [1080, 390],
      [1210, 322],
      [1300, 303],
      [1440, 205],
    ],
    440,
    wash(300, 440, ["#37442e", "#878655"]),
  );
  ridge(
    [
      [0, 210],
      [561, 288],
      [739, 351],
      [818, 360],
      [925, 400],
      [1020, 438],
    ],
    440,
    wash(335, 440, ["#313824", "#535c3b"]),
    13,
  );
  ridge(
    [
      [1077, 440],
      [1173, 380],
      [1220, 374],
      [1340, 295],
      [1440, 256],
    ],
    440,
    wash(280, 440, ["#20291e", "#474f33"]),
    23,
  );

  ink.fillStyle = wash(440, 650, ["#928959", "#404730", "#16170e"]);
  ink.fillRect(0, 440, 1440, 210);
  for (let i = 0; i < 2500; i++) {
    const y = random() * 200;
    oval(
      600 + random() * 850,
      440 + y,
      random() * 28,
      0.3 + random() * 0.8,
      random() < 0.5 ? "#191c1359" : "#e4cf831f",
    );
    if (i % 4 === 0)
      oval(
        moon + (random() + random() - 1) * (45 + y * 0.55),
        440 + y,
        random() * 18,
        0.35 + random() * 0.8,
        "#ffe39588",
      );
  }
  ridge(
    [
      [0, 260],
      [560, 340],
      [720, 402],
      [840, 424],
      [884, 456],
      [956, 469],
    ],
    470,
    "#2a301f",
    24,
  );
  ridge(
    [
      [1165, 480],
      [1207, 470],
      [1260, 424],
      [1320, 403],
      [1440, 340],
    ],
    481,
    "#262d1c",
    35,
  );
  // A single coastal trading boat.
  ink.save();
  ink.translate(1006, 502);
  ink.fillStyle = dark;
  ink.fill(new Path2D("M-35 -8 Q0 -2 35 -11 L22 0 H-19 Z M-2 -5 V-72 H0 V-5"));
  ink.fillStyle = "#dbc380";
  ink.fill(new Path2D("M1 -66 Q21 -50 20 -17 L1 -14 Z M-5 -55 L-5 -16 L-21 -16 Q-10 -30 -5 -55"));
  for (let j = 0; j < 8; j++) oval(1, j * 3 + 2, 25 - j * 2, 1.1, "#2428189c");
  ink.restore();
  ridge(
    [
      [0, 320],
      [510, 418],
      [685, 476],
      [743, 525],
      [830, 549],
      [904, 584],
    ],
    585,
    dark,
    48,
  );
  ridge(
    [
      [1140, 578],
      [1257, 548],
      [1311, 501],
      [1440, 426],
    ],
    580,
    dark,
    65,
  );
  for (const [x, y, size] of [
    [1400, 472, 207],
    [1340, 505, 137],
    [1440, 444, 253],
    [731, 530, 96],
    [685, 503, 141],
  ])
    pine(x, y, size, dark);
  ink.fillStyle = wash(505, 650, ["#16170e00", "#16170e"]);
  ink.fillRect(0, 505, 1440, 145);
  if (!mobile) {
    const shade = ink.createLinearGradient(300, 0, 920, 0);
    shade.addColorStop(0, "#16170e");
    shade.addColorStop(0.48, "#16170ee8");
    shade.addColorStop(1, "#16170e00");
    ink.fillStyle = shade;
    ink.fillRect(0, 0, 1440, 650);
  } else {
    ink.fillStyle = wash(0, 150, ["#16170e", "#16170e00"]);
    ink.fillRect(0, 0, 1440, 150);
  }
  const paper = ink.getImageData(0, 0, canvas.width, canvas.height);
  const pixels = paper.data;
  for (let i = 0; i < pixels.length; i += 4) {
    const grain = (random() + random() - 1) * Math.min(37, pixels[i] * 0.33);
    for (let j = 0; j < 3; j++) pixels[i + j] += grain;
  }
  ink.putImageData(paper, 0, 0);
}
new ResizeObserver(printShore).observe(canvas);
