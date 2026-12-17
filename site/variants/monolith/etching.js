// Draw a relief in grayscale, then print it in two inks with seeded stipple.
const canvas = document.querySelector("canvas");
const pen = canvas.getContext("2d");
pen.scale(canvas.width / 600, canvas.height / 600);
const ink = (n) => `rgb(${n},${n},${n})`;
function shape(points, tone, edge = 15) {
	pen.beginPath();
	for (const [x, y] of points) pen.lineTo(x, y);
	pen.closePath();
	pen.fillStyle = ink(tone);
	pen.fill();
	pen.strokeStyle = ink(edge);
	pen.lineWidth = 0.8;
	pen.stroke();
}
function line(a, b, tone = 160, width = 0.65) {
	pen.beginPath();
	pen.moveTo(...a);
	pen.lineTo(...b);
	pen.strokeStyle = ink(tone);
	pen.lineWidth = width;
	pen.stroke();
}
function disc(x, y, r, tone) {
	pen.beginPath();
	pen.arc(x, y, r, 0, Math.PI * 2);
	pen.fillStyle = ink(tone);
	pen.fill();
}
// Work in local coordinates on either face of a block.
function wall(x, y, dir, w, h, light, bays = 0, opening = h - 16) {
	pen.save();
	pen.transform(dir, 0.5, 0, 1, x, y);
	const shade = pen.createLinearGradient(0, 0, w * 0.4, h);
	shade.addColorStop(0, ink(light));
	shade.addColorStop(1, ink(light * 0.42));
	pen.fillStyle = shade;
	pen.fillRect(0, 0, w, h);
	pen.strokeStyle = ink(35);
	pen.strokeRect(0, 0, w, h);
	for (let i = 0; i < bays; i++) {
		const span = w / bays,
			cx = span * (i + 0.5),
			r = span * 0.32;
		const bottom = opening,
			spring = Math.min(24 + r, bottom - r);
		pen.save();
		pen.beginPath();
		pen.moveTo(cx - r, bottom);
		pen.lineTo(cx - r, spring);
		pen.bezierCurveTo(
			cx - r,
			spring - r * 1.55,
			cx + r,
			spring - r * 1.55,
			cx + r,
			spring,
		);
		pen.lineTo(cx + r, bottom);
		pen.closePath();
		pen.clip();
		pen.fillStyle = ink(6);
		pen.fillRect(0, 0, w, h);
		shape(
			[
				[cx - r, bottom],
				[cx - r, 0],
				[cx - r * 0.42, 0],
				[cx - r * 0.42, bottom - r * 0.58],
			],
			dir === 1 ? 54 : 155,
		);
		shape(
			[
				[cx - r, bottom],
				[cx, bottom - r],
				[cx + r * 2, bottom - r],
				[cx + r, bottom],
			],
			190,
		);
		pen.restore();
	}
	pen.restore();
}
function block(x, y, w, h, bays = 0, right = 0, opening) {
	wall(x - w, y + w / 2, 1, w, h, 180, bays, opening);
	wall(x + w, y + w / 2, -1, w, h, 60, right, opening);
	shape(
		[
			[x, y],
			[x + w, y + w / 2],
			[x, y + w],
			[x - w, y + w / 2],
		],
		229,
	);
}
// Stair flights rise away from the viewer. The stringer is drawn first.
function flight(x, y, dir, n, step, w, rise, depth) {
	const end = x + dir * n * step,
		top = y - n * (step / 2 + rise);
	shape(
		[
			[x, y],
			[end, top],
			[end, top + depth],
			[x, y + depth],
		],
		dir > 0 ? 44 : 147,
	);
	for (let i = n - 1; i >= 0; i--) {
		const a = x + dir * i * step,
			b = y - i * (step / 2 + rise);
		const c = a - dir * w,
			d = b - w / 2;
		shape(
			[
				[a, b],
				[c, d],
				[c, d - rise],
				[a, b - rise],
			],
			dir > 0 ? 103 : 47,
		);
		shape(
			[
				[a, b - rise],
				[c, d - rise],
				[c + dir * step, d - rise - step / 2],
				[a + dir * step, b - rise - step / 2],
			],
			240,
		);
	}
}
let seed = 782;
function random() {
	seed = (seed * 16807) % 2147483647;
	return seed / 2147483647;
}
for (let i = 0; i < 235; i++) {
	const x = random() * 600,
		y = random() * 600;
	if (Math.hypot(x - 300, y - 300) < 285)
		disc(x, y, random() * 0.78, 90 + random() * 130);
}
for (const [x, y, s] of [
	[102, 205, 5],
	[205, 60, 3],
	[440, 76, 5],
	[541, 315, 4],
	[398, 519, 3],
	[60, 383, 3],
]) {
	shape(
		[
			[x - s, y],
			[x - 0.65, y - 0.65],
			[x, y - s * 1.6],
			[x + 0.65, y - 0.65],
			[x + s, y],
			[x + 0.65, y + 0.65],
			[x, y + s * 1.6],
			[x - 0.65, y + 0.65],
		],
		222,
		190,
	);
}
pen.fillStyle = "#ff0000";
pen.beginPath();
pen.arc(184, 156, 85, 0, 2 * Math.PI);
pen.fill();
block(309, 26, 86, 316, 1, 3, 90);
wall(395, 170, -1, 86, 211, 67, 1, 155);
block(456, 176, 74, 192, 2, 1, 151);
block(167, 260, 94, 111, 2, 2, 111);
flight(177, 346, 1, 16, 7, 46, 6, 72);
block(327, 248, 88, 167, 2, 1, 167);
wall(414, 331, -1, 42, 82, 48);
wall(372, 310, 1, 42, 82, 150);
flight(414, 331, 1, 10, 6, 42, 6, 56);
// A gallery joins the two towers across the foreground.
wall(530, 366, -1, 203, 59, 70);
wall(125, 367, 1, 202, 62, 169, 5, 62);
shape(
	[
		[125, 367],
		[179, 340],
		[327, 414],
		[475, 340],
		[530, 367],
		[327, 469],
	],
	226,
);
shape(
	[
		[351, 436],
		[303, 412],
		[303, 432],
		[351, 456],
	],
	54,
);
flight(351, 436, -1, 16, 7, 48, 5, 28);
flight(253, 562, 1, 15, 7, 48, 4.8, 18);
// A solitary visitor at the upper landing.
function visitor(x, y) {
	line([x, y], [x + 25, y + 12], 58, 2);
	disc(x, y - 21, 2.6, 4);
	shape(
		[
			[x - 3, y - 17],
			[x, y - 19],
			[x + 3, y - 17],
			[x + 2, y - 9],
			[x - 2, y - 9],
		],
		4,
	);
	line([x - 1, y - 10], [x - 2, y], 4, 1.8);
	line([x + 1, y - 10], [x + 2, y], 4, 1.8);
}
visitor(306, 76);
const print = pen.getImageData(0, 0, canvas.width, canvas.height);
const pixels = print.data;
for (let i = 0; i < pixels.length; i += 4) {
	if (!pixels[i + 3]) continue;
	const sun = pixels[i] !== pixels[i + 1];
	const x = (i / 4) % canvas.width,
		y = Math.floor(i / 4 / canvas.width);
	const density = sun ? 1.09 : pixels[i] / 255;
	const hatch = (x + 2 * y) % 9 < 2 ? -0.14 : 0.04;
	const exposure = density + (sun ? 0 : hatch);
	const value = Math.max(0, Math.min(1, 0.5 + (exposure - random()) * 1.85));
	pixels[i] = 22 + value * (sun ? 173 : 217);
	pixels[i + 1] = 23 + value * (sun ? 175 : 209);
	pixels[i + 2] = 14 + value * (sun ? 76 : 177);
}
pen.putImageData(print, 0, 0);
