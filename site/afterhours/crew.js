// Hollow's trail runs in world coordinates, with sprite-local +x facing forward.
const ink = "#08141c",
  steel = "#455560",
  brass = "#e2a248",
  jade = "#7abeb0",
  rust = "#d9784d";
const tau = 2 * Math.PI;
const { round: R, sin, cos } = Math;
const haulers = [
  // Direction, starting phase, cargo, helmet, and where on the trail (a fraction of
  // the width) it trips once a loop.
  [1, 0.16, "planks", brass],
  [1, 0.49, "pack", jade, 0.6],
  [1, 0.84, "crate", rust],
  [-1, 0.28, "pack", brass],
  [-1, 0.63, "crate", jade, 0.42],
  [-1, 0.91, "planks", rust],
];

/** A fall, in seconds: it pitches forward, lies face down, tries once, and stands back up. */
const FALL = 4.2;
function fallAngle(s) {
  const flat = Math.PI / 2;
  const ease = (x) => x * x * (3 - 2 * x);
  if (s < 0.45) return flat * (s / 0.45) ** 2;
  // A small bounce as it lands.
  if (s < 0.6) return flat - 0.14 * sin((Math.PI * (s - 0.45)) / 0.15);
  // One failed push-up while it lies there.
  if (s > 2.3 && s < 2.7) return flat - 0.18 * sin((Math.PI * (s - 2.3)) / 0.4);
  if (s < FALL - 0.6) return flat;
  return flat * (1 - ease((s - (FALL - 0.6)) / 0.6));
}

// One 24-pixel stride. During stance, distance + offset is the
// unchanging position of the foot on the trail, even on a slope.
export function stride(distance, phase) {
  const progress = (distance + phase) % 24;
  const swing = Math.max(0, (progress - 12) / 12);
  return {
    offset: 6 - progress + R(24 * swing * swing * (3 - 2 * swing)),
    lift: R(4 * sin(Math.PI * swing)),
  };
}

/** Cargo and the gripper under it; `part` draws one of them, for a hauler who dropped its load. */
function load({ box, line }, kind, part = "all") {
  if (kind === "pack") {
    box(ink, -15, -17, 9, 13);
    box("#724434", -14, -16, 7, 11);
    box("#bd6942", -14, -16, 7, 4);
    box("#fed585", -14, -16, 7);
    box("#392f28", -12, -15, 2, 9);
    box("#ffe090", -12, -12, 2, 2);
    // Rolled bed mat.
    box(ink, -16, -20, 10, 5);
    box("#78945f", -15, -19, 8, 3);
    box("#c6cc86", -15, -19, 7);
    box("#3d4c3d", -13, -19, 1, 3);
    box("#39443b", -9, -19, 1, 3);
    return;
  }
  if (part === "arm") {
    // Only the gripper, below.
  } else if (kind === "crate") {
    box(ink, 5, -15, 14, 13);
    box("#9e5a32", 6, -14, 12, 11);
    box("#e7ac60", 6, -14, 12);
    box("#e7ac60", 6, -13, 1, 10);
    box("#edb761", 6, -5, 12);
    line("#e2a65c", 7, -6, 16, -13);
    line("#e2a65c", 7, -13, 16, -6);
    box("#583621", 16, -13, 2, 8);
  } else {
    for (let j = 0; j < 2; j++) {
      const y = -12 + j * 4;
      box(ink, -18 + j * 3, y, 40, 5);
      box("#ad6337", -17 + j * 3, y + 1, 38, 3);
      box("#ffd083", -17 + j * 3, y + 1, 38);
      box("#7e412b", 9 - j * 10, y + 2, 6);
      box("#ffbe6d", 18 + j * 3, y + 1, 3, 3);
    }
  }
  if (part === "cargo") return;
  // Gripper wraps under the cargo.
  line(ink, -5, -11, 1, -6, 3);
  line(steel, -5, -11, 2, -6, 2);
  box("#bcd4c5", -5, -11, 3, 3);
  box(steel, 1, -6, 8, 3);
  box("#d7e2cf", 7, -7, 3, 3);
}

function haul(t, i, tools, width, ground) {
  const { ctx, box, line, oval, body, helmet, beam } = tools;
  const [direction, start, cargo, color, trips] = haulers[i];
  let f = (t + start) % 1;
  let down = 0;
  if (trips !== undefined) {
    // The lap still takes one loop: it stops where it trips and walks a little faster
    // for the rest of the lap.
    const length = FALL / 24;
    const at =
      (direction > 0 ? trips * width + 32 : width + 32 - trips * width) /
      (width + 64);
    const since = (t - at + start + 2) % 1;
    if (since < length) {
      f = at;
      down = fallAngle(since * 24);
    } else f = (at + (since - length) / (1 - length)) % 1;
  }
  const distance = R((width + 64) * f);
  const x = direction > 0 ? distance - 32 : width + 32 - distance;
  const y = ground(x) + (direction > 0 ? -4 : 5);
  const slope = (dx) => ground(x + dx * direction) - ground(x);
  const bob = R(1 - cos((tau * distance) / 12));
  ctx.save();
  ctx.translate(x, y);
  ctx.scale(direction, 1);
  oval("#060e1177", 0, 0, 11, 2);
  // Face down: pitch forward about the front foot.
  if (down) {
    ctx.translate(6, 0);
    ctx.rotate(down);
    ctx.translate(-6, 0);
  }
  for (const phase of [0, 12]) {
    const { offset, lift } = stride(distance, phase);
    const bottom = slope(offset) - lift;
    const knee = R(offset / 2) + lift;
    line(ink, -2, -9 - bob, knee - 2, -6 - lift, 3);
    line(ink, knee - 2, -6 - lift, offset - 2, bottom - 3, 3);
    box(phase ? steel : "#303e47", knee - 1, -6 - lift, 2, 2);
    box(ink, offset - 2, bottom - 3, 6, 3);
    box(phase ? color : "#83949d", offset - 1, bottom - 3, 4);
  }
  ctx.translate(0, -bob);
  const head = -22;
  // Face down, the lamp lights only the patch of trail under it.
  if (down < 0.3) beam(t, i, f, head, bob, slope);
  body(color, R(-cos((tau * distance) / 24) * 4));
  helmet(t, i, head, color);
  // A pack stays on its back; what it carried in front lands on the trail ahead.
  const drops = down > 0 && cargo !== "pack";
  load(tools, cargo, drops ? "arm" : "all");
  if (down >= 0.3) tools.glow(12, head + 6, 12, "#ffd98066");
  ctx.restore();
  if (drops) {
    const k = Math.min(1, down / (Math.PI / 2));
    ctx.save();
    // Thrown clear of its head as it falls, tossed back into its hands as it stands.
    ctx.translate(
      x + direction * R(44 * k),
      y + R(2 * k - 10 * sin(Math.PI * k)),
    );
    ctx.scale(direction, 1);
    load(tools, cargo, "cargo");
    ctx.restore();
  }
}

// Two blows every two seconds, then a pause. Each blow lifts the hammer slowly, brings
// it down fast and lets it bounce a little off the nail. swing() is how far it is
// raised (0 on the roof, 1 at the top); impact() is the time since it last landed, as
// a fraction of a blow, or 1 when it is not falling back from a blow.
const BLOW = 0.3;
function blow(t) {
  const cycle = (t * 12) % 1;
  return cycle < 2 * BLOW ? (cycle % BLOW) / BLOW : -1;
}
function swing(t) {
  const b = blow(t);
  if (b < 0) return 0;
  if (b < 0.6) {
    const x = b / 0.6;
    return 1 - (1 - x) ** 2;
  }
  if (b < 0.72) return 1 - ((b - 0.6) / 0.12) ** 2;
  return 0.12 * sin((Math.PI * (b - 0.72)) / 0.28);
}
function impact(t) {
  const b = blow(t);
  return b >= 0.72 ? (b - 0.72) * 1.1 : 1;
}

// Two stationary carpenters share a trestle. One holds the roof steady
// while the other taps the nails home, then pauses between pairs of blows.
function workshop(t, tools, x, y) {
  const { ctx, box, line, oval, glow, body, helmet } = tools;
  ctx.save();
  ctx.translate(x, y);
  glow(0, -14, 49, "#fcb94f43");
  box("#232a20", -38, 0, 76, 4);
  box("#78613a", -38, 0, 76);
  for (let j = -33; j <= 33; j += 22) {
    line("#1f211c", j, 3, j, 24, 3);
    line("#564427", j, 3, j + 9, 12, 2);
  }
  // Work light and spare lumber.
  box("#25231d", -35, -36, 2, 36);
  box("#493720", -35, -37, 13, 2);
  box(ink, -26, -36, 1, 5);
  box("#98512a", -30, -32, 9, 2);
  box("#ffe19a", -29, -30, 7, 4);
  box("#fffae0", -28, -30, 4, 3);
  glow(-26, -28, 22, "#ffb033ad");
  for (let j = 0; j < 3; j++) {
    box("#884429", 32 + j * 2, -4 - j * 4, 18, 3);
    box("#eeb963", 32 + j * 2, -4 - j * 4, 18);
  }
  for (const side of [-1, 1]) {
    ctx.save();
    ctx.scale(-side, 1);
    ctx.translate(-23, 0);
    const shell = side < 0 ? rust : brass;
    for (const dx of [-5, 3]) {
      box(ink, dx, -8, 4, 8);
      box(steel, dx + 1, -6, 2, 4);
      box(shell, dx, -3, 6, 2);
    }
    // The holder keeps still; the one with the hammer straightens as it raises it.
    const nod = side > 0 ? -R(swing(t)) : 0;
    body(shell, 0);
    helmet(t, 2, -22 + nod, shell);
    line(steel, -4, -10, 6, -14, 3);
    line("#c2ccc2", 5, -14, 12, -16 + nod, 2);
    box(ink, 11, -17 + nod, 3, 4);
    ctx.restore();
  }
  // Bench top, braces, shelf.
  for (const dx of [-12, 10]) box("#593620", dx, -10, 3, 10);
  box("#ab6f33", -12, -5, 24, 2);
  box(ink, -17, -12, 35, 4);
  box("#db8c3f", -17, -12, 35, 2);
  box("#ffde8d", -17, -12, 35);
  // A tiny pitched-roof birdhouse with a round opening and perch.
  box("#8c4729", -8, -24, 16, 12);
  for (let j = 0; j < 5; j++) box("#e2a453", -7 + j * 3, -24, 2, 12);
  for (let j = 0; j < 8; j++) box("#f1bf6c", -j, -31 + j, 1 + 2 * j);
  oval("#2b2118", 0, -21, 3);
  box("#743721", -3, -16, 7, 2);
  box("#ffe9a5", -3, -16, 6);
  for (const s of [-1, 1]) {
    line(ink, -1, -33, s * 10 - 1, -24, 3);
    line("#bc5935", -1, -34, s * 10 - 1, -25, 2);
    line("#ffa451", 0, -34, s * 10, -25);
  }
  const rise = swing(t);
  const hit = impact(t);
  // The handle turns about the right carpenter's hand: raised beside its helmet, then
  // down until the head rests on the roof.
  const px = 10,
    py = -15 - R(rise);
  // Raised over the helmet's front, then down onto the roof.
  const angle = -1.92 + rise * 0.7;
  const dx = cos(angle),
    dy = sin(angle);
  const hx = px + dx * 14,
    hy = py + dy * 14;
  line("#794023", px, py, R(hx), R(hy), 2);
  line("#f5b358", px, py, R(hx), R(hy));
  // The head, pixel by pixel across the handle's end: outline, steel, a lit striking edge.
  for (let gy = R(hy) - 5; gy <= R(hy) + 5; gy++) {
    for (let gx = R(hx) - 5; gx <= R(hx) + 5; gx++) {
      const ox = gx + 0.5 - hx,
        oy = gy + 0.5 - hy;
      const across = -ox * dy + oy * dx,
        along = ox * dx + oy * dy;
      if (Math.abs(across) > 3.8 || Math.abs(along) > 2.2) continue;
      const rim = Math.abs(across) > 2.8 || Math.abs(along) > 1.2;
      box(rim ? ink : along > 0 ? "#e9ead8" : "#a9bfbc", gx, gy);
    }
  }
  if (hit < 0.32) {
    for (let j = 0; j < 5; j++) {
      box(
        "#ffdd87",
        9 + hit * (j * 13 - 17),
        -26 - hit * (42 + j * 2) + 95 * hit * hit,
      );
    }
  }
  ctx.restore();
}

/** A roofed notice board by the trail: three columns of pinned cards. */
function noticeBoard({ ctx, box, line, glow }, x, y) {
  ctx.save();
  ctx.translate(x, y);
  glow(0, -40, 46, "#fcb94f26");
  for (const dx of [-30, 26]) {
    box(ink, dx, -60, 5, 61);
    box("#5a3c22", dx + 1, -60, 3, 61);
    box("#7d5531", dx + 1, -60, 1, 61);
  }
  // Frame and cork.
  box(ink, -35, -62, 71, 44);
  box("#6a4528", -34, -61, 69, 42);
  box("#3b2a1b", -32, -59, 65, 38);
  box("#4c3622", -32, -59, 65, 1);
  // Gable roof: shingles under a lit ridge, and a plank eave.
  for (let j = 0; j < 9; j++) {
    const hw = 4 + R(j * 4.5);
    box(ink, -hw, -74 + j, 2 * hw + 1, 1);
    if (j > 0) box(j % 3 ? "#7b4529" : "#5e3420", -hw + 2, -74 + j, 2 * hw - 3, 1);
    if (j > 0) box("#d98c4c", -hw + 1, -74 + j, 2, 1);
  }
  box(ink, -42, -65, 85, 3);
  box("#b0683a", -41, -65, 83);
  box("#ffcf8a", -41, -65, 34);
  // Columns: a header tab, then cards with a pin and a scribbled line or two.
  const columns = [
    [-30, "#c9c2a0", ["#e9dfb8", "#e9dfb8", "#d8c98f", "#e9dfb8"]],
    [-9, "#ffcf6a", ["#ffd77a", "#e9dfb8"]],
    [12, "#a9c98a", ["#b9d59a", "#b9d59a"]],
  ];
  for (const [cx, head, cards] of columns) {
    box(head, cx, -56, 19, 2);
    if (cx > -30) box("#2c1f15", cx - 2, -56, 1, 34);
    cards.forEach((c, i) => {
      const cy = -51 + i * 7;
      box("#1d140d", cx + 1, cy + 1, 18, 6);
      box(c, cx, cy, 18, 6);
      box("#8a7a58", cx + 2, cy + 2, 11 - ((i * 5) % 7), 1);
      if (i % 2 === 0) box("#8a7a58", cx + 2, cy + 4, 7, 1);
      box(rust, cx + 15, cy + 1, 2, 2);
    });
  }
  ctx.restore();
}

export function drawCrew(t, tools, width, ground) {
  noticeBoard(tools, 782, ground(782) + 1);
  workshop(t, tools, 579, ground(579) - 39);
  haulers.forEach((_, i) => haul(t, i, tools, width, ground));
}
