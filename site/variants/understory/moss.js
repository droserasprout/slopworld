// Each integer is one row of the hand-lettered masthead, read from the left.
const letters = {
	S: [62, 127, 99, 96, 62, 3, 99, 127, 62],
	l: [14, 14, 6, 6, 6, 6, 6, 7, 3],
	o: [0, 0, 30, 63, 51, 51, 51, 63, 30],
	p: [0, 0, 62, 63, 51, 51, 51, 63, 62, 48, 48],
	W: [387, 387, 387, 387, 411, 411, 511, 255, 102],
	r: [0, 0, 55, 63, 56, 48, 48, 48, 48],
	d: [3, 3, 31, 63, 51, 51, 51, 63, 31],
};
const heading = document.querySelector("h1");
let offset = 0;
let path = "";
for (const letter of heading.textContent) {
	const rows = letters[letter];
	const width = Math.max(...rows).toString(2).length;
	rows.forEach((row, y) => {
		for (let x = 0; x < width; x++) {
			if (row & (1 << (width - x - 1)))
				path += "M" + (offset + x) + " " + y + "h1v1h-1Z";
		}
	});
	offset += width + 1;
}
heading.setAttribute("aria-label", heading.textContent);
heading.innerHTML =
	'<svg aria-hidden="true" viewBox="0 0 ' +
	(offset - 1) +
	' 11" shape-rendering="crispEdges"><path fill="currentColor" d="' +
	path +
	'"/></svg>';

const canvas = document.querySelector("canvas");
const ctx = canvas.getContext("2d");

function draw() {
	const mobile = matchMedia("(max-width:760px)").matches;
	const h = (canvas.height = mobile ? 210 : 174);
	const w = (canvas.width = Math.round(
		(canvas.clientWidth * h) / canvas.clientHeight,
	));
	const x0 = Math.round(w * (mobile ? 0.56 : 0.775));
	const base = h - 22;
	const scale = mobile ? 0.67 : Math.min(1, w / 530);
	let seed = 174;
	function rand() {
		seed = (seed * 16807) % 2147483647;
		return seed / 2147483647;
	}
	function dot(x, y, color, width = 1, height = 1) {
		ctx.fillStyle = color;
		ctx.fillRect(Math.round(x), Math.round(y), width, height);
	}
	function glow(x, y, r, color) {
		const light = ctx.createRadialGradient(x, y, 0, x, y, r);
		light.addColorStop(0, color);
		light.addColorStop(1, "transparent");
		dot(x - r, y - r, light, 2 * r, 2 * r);
	}
	dot(0, 0, "#11170f", w, h);
	glow(x0, base - 36, 165, "#56642a");
	glow(w * 0.15, h, 110, "#303b19");
	// A frond is a curved stem with paired, tapering leaflets.
	function fern(x, y, length, lean, color, edge) {
		for (let i = 0; i < length; i++) {
			const t = i / length;
			const u = x + lean * t * t;
			const v = y - i;
			dot(u, v, color, 2);
			if (i % 5 || t < 0.12) continue;
			for (const side of [-1, 1]) {
				const size = length * 0.18 * (1 - t * t) * (0.75 + rand() * 0.5);
				for (let j = 0; j < size; j++) {
					const a = u + j * (side + (lean / length) * 0.6);
					const b = v - j * (0.7 - (side * lean) / length + t);
					dot(a, b, color, 2, Math.ceil(3 * (1 - j / size)));
					dot(a, b, edge);
				}
			}
		}
	}
	for (let i = 0; i < 27; i++) {
		const x = x0 + (rand() - 0.5) * 260 * scale;
		fern(
			x,
			base + 8,
			(34 + rand() * 76) * scale,
			(rand() - 0.5) * 65 * scale,
			"#202c16",
			"#293619",
		);
	}
	for (let i = 0; i < w * 0.32; i++) {
		const x = rand() * w,
			y = h * (0.19 + rand() * 0.78);
		if (mobile && y < h * 0.53) continue;
		if (x < w * 0.56 && y < h * 0.8) continue;
		if (rand() < 0.25) glow(x, y, 5, "#bbc93555");
		dot(x, y, rand() < 0.3 ? "#ddd869" : "#788631");
	}
	function floor(x) {
		const d = (x - x0) / scale;
		return (
			h -
			9 -
			19 * Math.exp((-d * d) / 7000) -
			12 * Math.exp((-x * x) / 1250) +
			3 * Math.sin(x * 0.09) +
			2 * Math.cos(x * 0.19)
		);
	}
	const moss = [
		"#141a0d",
		"#202810",
		"#303d13",
		"#465715",
		"#647921",
		"#8d9e2c",
		"#b7c640",
		"#dae45a",
		"#fffa98",
	];
	function bank(depth, light) {
		for (let x = 0; x < w; x++) {
			const y = floor(x) + depth;
			dot(x, y, moss[0], 1, h);
			for (let i = 0; i < 9; i++) {
				const b = y + rand() * 17 - 3;
				const brightness = Math.max(
					0,
					Math.floor(light + rand() * 3 - (b - y) * 0.44),
				);
				const lean = rand() * 5 - 2.5;
				const length = 2 + rand() * 5;
				for (let j = 0; j < length; j++)
					dot(
						x + (lean * j) / length,
						b - j,
						moss[Math.max(0, brightness - Math.floor((length - j) * 0.8))],
						2,
					);
				dot(x + lean, b - length, moss[brightness], rand() < 0.5 ? 1 : 2);
			}
		}
	}
	bank(-1, 3);
	fern(
		x0 - 62 * scale,
		base + 6,
		78 * scale,
		-42 * scale,
		"#394919",
		"#657223",
	);
	fern(x0 + 63 * scale, base, 95 * scale, 48 * scale, "#394919", "#69772a");

	// Paint each cap column by column, from the gills to the speckled crown.
	function mushroom(dx, size, tilt) {
		const x = x0 + Math.round(dx * scale);
		const r = Math.round(size * scale);
		const y = Math.round(floor(x) - r * 1.55);
		glow(x, y, r * 1.9, "#ffe04755");
		for (let i = 0; i < r * 2; i++) {
			const t = i / (r * 1.75);
			const mid = x + r * tilt * 1.65 * t + Math.sin(t * 4) * r * 0.08;
			const radius = r * (0.105 + 0.09 * t * t + 0.055 * Math.exp(-t * 10));
			for (let j = -Math.floor(radius); j <= radius; j++) {
				const value = (i / r) * 0.49 + (j / radius) * 0.24 + rand() * 0.1;
				dot(
					mid + j,
					y + i,
					value < 0.18
						? "#fffbb1"
						: value < 0.4
							? "#f3d567"
							: value < 0.63
								? "#b38d31"
								: value < 0.84
									? "#785927"
									: "#45351c",
				);
			}
		}
		const gold = [
			"#fffaba",
			"#fff07a",
			"#ffda49",
			"#f4b832",
			"#da8d24",
			"#b36921",
			"#844320",
		];
		for (let i = -r; i <= r; i++) {
			const t = i / r,
				curve = Math.sqrt(1 - t * t);
			const rim = y + tilt * i + Math.sin(t * 6) * r * 0.035;
			const lip = Math.round(rim - r * 0.13 * curve);
			const top = Math.round(
				rim - r * curve * (0.59 + 0.42 * Math.exp(-t * t * 5)),
			);
			for (let j = lip; j <= rim + r * 0.22 * curve; j++) {
				const stripe = Math.sin((i / (1 + ((j - rim) / r) * 1.9)) * 0.93);
				dot(
					x + i,
					j,
					stripe > 0.25 ? "#ffffab" : stripe > -0.55 ? "#ffe061" : "#efac37",
				);
			}
			for (let j = top; j <= lip; j++) {
				const v = (j - top) / r;
				const shade =
					1.25 +
					2 * t +
					2.8 * v +
					1.2 * t * t +
					rand() * 0.72 +
					0.23 * Math.sin(i * 0.9);
				dot(x + i, j, gold[Math.max(0, Math.min(6, Math.floor(shade)))]);
			}
			dot(x + i, top, "#ffe471");
			dot(x + i, lip, "#fff38b");
		}
		for (let k = 0; k < r * 0.85; k++) {
			const t = rand() * 1.65 - 0.83;
			const v = rand() * 0.42 + 0.26;
			if ((v > 0.53 && Math.abs(t) > 0.5) || (Math.abs(t) > 0.68 && v > 0.39))
				continue;
			dot(
				x + t * r,
				y + r * (tilt * t - v),
				"#fff19a",
				1 + Math.floor(rand() * r * 0.075),
				rand() < 0.3 ? 2 : 1,
			);
		}
		glow(x, y + r * 0.13, r * 0.78, "#ffec5955");
	}
	mushroom(45, 23, -0.23);
	mushroom(-4, 41, 0.15);
	mushroom(-48, 19, 0.32);
	mushroom(67, 12, -0.32);
	bank(6, 5);

	function dew(x, y, r) {
		glow(x, y, 2 * r, "#dbf96b55");
		for (let i = -r; i <= r; i++)
			for (let j = -r; j <= r; j++) {
				const d = Math.hypot(i, j);
				if (d > r) continue;
				dot(
					x + i,
					y + j,
					d > r - 0.8
						? "#bcf9c4"
						: j > r * 0.45
							? "#e4ffbf"
							: j > 0
								? "#78c197"
								: "#215444",
				);
			}
		dot(x - 1, y - 1, "#ffffdf", r > 3 ? 2 : 1, 2);
	}
	for (let x = 3; x < w; x += 14 + rand() * 38)
		dew(x, floor(x) - 4, rand() < 0.8 ? 1 : 2);
	dew(x0 + 27 * scale, floor(x0 + 27 * scale) - 10, mobile ? 4 : 6);
	dew(x0 - 68 * scale, floor(x0 - 68 * scale) - 9, 4);
	function beetle(x) {
		const y = floor(x) - 9;
		const sprite = [
			"..........#.#",
			"...#####...#.",
			"..#**ooo###..",
			".#*oo#oor###.",
			"#ro#ooor####.",
			"#rrrrrr#####.",
			".########..#.",
			"..#...#..#...",
		];
		const ink = { "#": "#14170f", "*": "#ffdc87", o: "#f1893e", r: "#ab4325" };
		sprite.forEach((row, j) =>
			[...row].forEach((p, i) => {
				if (ink[p]) dot(x + i - 6, y + j, ink[p]);
			}),
		);
	}
	beetle(x0 - 32 * scale);
	beetle(Math.round(w * (mobile ? 0.91 : 0.15)));
	const fade = ctx.createLinearGradient(0, h - 17, 0, h);
	fade.addColorStop(0, "#16170e00");
	fade.addColorStop(1, "#16170e");
	dot(0, h - 17, fade, w, 17);
}
new ResizeObserver(draw).observe(canvas);
