// Hollow's trail runs in world coordinates, with sprite-local +x facing forward.
const ink = "#08141c",
  steel = "#455560",
  brass = "#e2a248",
  jade = "#7abeb0",
  rust = "#d9784d";
const tau = 2 * Math.PI;
const { round: R, sin, cos } = Math;
const haulers = [
  // Direction, starting phase, cargo and helmet.
  [1, 0.16, "planks", brass],
  [1, 0.49, "pack", jade],
  [1, 0.84, "crate", rust],
  [-1, 0.28, "pack", brass],
  [-1, 0.63, "crate", jade],
  [-1, 0.91, "planks", rust],
];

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

function load({ box, line }, kind) {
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
  if (kind === "crate") {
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
  // Gripper wraps under the cargo.
  line(ink, -5, -11, 1, -6, 3);
  line(steel, -5, -11, 2, -6, 2);
  box("#bcd4c5", -5, -11, 3, 3);
  box(steel, 1, -6, 8, 3);
  box("#d7e2cf", 7, -7, 3, 3);
}

function haul(t, i, tools, width, ground) {
  const { ctx, box, line, oval, body, helmet, beam } = tools;
  const [direction, start, cargo, color] = haulers[i];
  const f = (t + start) % 1;
  const distance = R((width + 64) * f);
  const x = direction > 0 ? distance - 32 : width + 32 - distance;
  const y = ground(x) + (direction > 0 ? -4 : 5);
  const slope = (dx) => ground(x + dx * direction) - ground(x);
  const bob = R(1 - cos((tau * distance) / 12));
  ctx.save();
  ctx.translate(x, y);
  ctx.scale(direction, 1);
  oval("#060e1177", 0, 0, 11, 2);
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
  beam(t, i, f, head, bob, slope);
  body(color, R(-cos((tau * distance) / 24) * 4));
  helmet(t, i, head, color);
  load(tools, cargo);
  ctx.restore();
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
    const nod = R(sin(t * tau * 6 + side));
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
  const cycle = (t * 12) % 1;
  const hit = cycle < 0.6 ? (cycle % 0.3) / 0.3 : 0;
  const rise = Math.pow(sin(Math.PI * hit), 2);
  const hx = R(9 + rise * 7),
    hy = R(-26 - rise * 9);
  line("#794023", 16, -15, hx, hy, 2);
  line("#f5b358", 16, -15, hx, hy);
  box(ink, hx - 3, hy - 2, 7, 5);
  box("#a9bfbc", hx - 2, hy - 1, 6, 3);
  box("#e9ead8", hx - 2, hy - 1, 6);
  if (hit < 0.32 && cycle < 0.6) {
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

export function drawCrew(t, tools, width, ground) {
  workshop(t, tools, 579, ground(579) - 39);
  haulers.forEach((_, i) => haul(t, i, tools, width, ground));
}
