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
	const pixel = mobile ? 1.65 : Math.max(2, canvas.clientHeight / 166);
	const w = (canvas.width = Math.round(canvas.clientWidth / pixel));
	const h = (canvas.height = Math.round(canvas.clientHeight / pixel));
	const mx = Math.round(w * (mobile ? 0.65 : 0.768));
	const my = Math.round(h * (mobile ? 0.55 : 0.36));
	const water = h - 48;
	let seed = 379;
	function random() {
		seed = (seed * 16807) % 2147483647;
		return seed / 2147483647;
	}
	function rect(x, y, width, height, color) {
		ctx.fillStyle = color;
		ctx.fillRect(
			Math.round(x),
			Math.round(y),
			Math.round(width),
			Math.round(height),
		);
	}
	function disc(x, y, r, color) {
		for (let i = -r; i <= r; i++) {
			const half = Math.round(Math.sqrt(r * r - i * i));
			rect(x - half, y + i, half * 2 + 1, 1, color);
		}
	}
	const sky = ctx.createLinearGradient(0, 0, 0, water);
	sky.addColorStop(0, "#121710");
	sky.addColorStop(0.55, "#24352a");
	sky.addColorStop(1, "#7b8851");
	rect(0, 0, w, h, sky);
	const halo = ctx.createRadialGradient(mx, my, 10, mx, my, 100);
	halo.addColorStop(0, "#d7d579a8");
	halo.addColorStop(0.42, "#babe662b");
	halo.addColorStop(1, "#a3bf7000");
	rect(0, 0, w, h, halo);
	for (let i = 0; i < w * 0.44; i++) {
		const x = random() * w,
			y = random() * water;
		if (i % 16 === 0) {
			rect(x - 1, y, 3, 1, "#dddd8c");
			rect(x, y - 2, 1, 5, "#dddd8c");
		}
		rect(x, y, 1, 1, random() < 0.32 ? "#efeed8" : "#b6c99480");
	}
	const radius = mobile ? 16 : 20;
	disc(mx, my, radius + 3, "#e5e18436");
	disc(mx, my, radius, "#e1db89");
	disc(mx + 1, my - 1, radius - 1, "#f9efb7");
	for (let i = 0; i < 22; i++) {
		const a = random() * 6.28,
			r = random() * 12;
		disc(
			mx + r * Math.cos(a),
			my + r * Math.sin(a),
			Math.floor(random() * 4),
			"#e9e09273",
		);
	}
	for (let i = 0; i < 40; i++) {
		const x = mx + random() * 260 - 130,
			y = my + random() * 45 - 9;
		if (Math.abs(x - mx) < 18) continue;
		for (let j = 0; j < 5; j++)
			rect(
				x + random() * 18 - 9,
				y + random() * 4,
				random() * 28,
				1,
				"#d0ce7429",
			);
	}

	// Branches grow in whorls, with broken edges on the moonlit side.
	function pine(x, base, size, color, light) {
		const top = base - size;
		rect(x, top, Math.max(1, size / 38), size, color);
		for (let y = 2; y < size * 0.89; y += 1 + Math.floor(y / 10)) {
			const reach = y * (0.14 + random() * 0.12);
			for (const dir of [-1, 1]) {
				for (let j = 0; j <= reach; j++) {
					const dy = y + j * 0.55 + random() * y * 0.045;
					const depth = (reach - j) * 0.85 + random() * 2 + 1;
					rect(x + dir * j, top + dy, 1, depth, color);
					if (light && dir === Math.sign(mx - x) && random() < 0.63)
						rect(x + dir * j, top + dy, 1, 1, light);
				}
			}
		}
	}
	for (let layer = 0; layer < 4; layer++) {
		const color = ["#65754a", "#495f40", "#324833", "#213427"][layer];
		for (let x = 0; x < w; x++) {
			const d = Math.abs(x - mx);
			const slope = Math.min(1, d / 94);
			const wave =
				8 * Math.sin(x * 0.062 + layer * 2) + 3 * Math.cos(x * 0.19 + layer);
			const y = water - 27 + layer * 8 - (17 + wave) * slope + random() * 2;
			rect(x, y, 1, water - y, color);
			if (layer >= 2 && random() < 0.5)
				pine(x, y + 1, 3 + random() * (5 + layer * 4 * slope), color);
		}
	}
	const lake = ctx.createLinearGradient(0, water, 0, h);
	lake.addColorStop(0, "#697b4e");
	lake.addColorStop(1, "#233426");
	rect(0, water, w, 48, lake);
	for (let i = 0; i < 600; i++) {
		const y = random() * 48;
		rect(
			mx - 135 + random() * 270,
			water + y,
			random() * 18,
			1,
			random() < 0.5 ? "#172e2480" : "#98aa7333",
		);
		if (i < 85)
			rect(
				mx + (random() - 0.5) * (12 + y * 0.8) - 5,
				water + y,
				random() * 13,
				1,
				random() < 0.5 ? "#e6dc8a99" : "#e6dc8a44",
			);
	}
	const cabin = mx - (mobile ? 57 : 68);
	const ground = water + 15;
	for (let x = 0; x < w; x++) {
		const d = Math.abs(x - mx);
		if (d < 32) continue;
		const y = ground + Math.max(-12, (53 - d) * 0.64) + Math.sin(x * 0.23) * 2;
		rect(x, y, 1, h, "#19261b");
		if (random() < 0.16 && (x < cabin - 16 || x > mx + 50))
			pine(x, y, 14 + random() * Math.min(95, d - 33), "#17261c", "#34462b");
	}

	// Small timber lookout, lit attic and split-pane windows.
	const wall = "#332918",
		roof = "#161b13",
		amber = "#f0b249";
	const block = (x, y, a, b, c) => rect(cabin + x, ground + y, a, b, c);
	block(-18, -17, 34, 18, wall);
	for (let y = -16; y < 0; y += 3) block(-18, y, 34, 1, "#564025");
	block(-12, -35, 4, 11, roof);
	block(-13, -36, 6, 2, "#373926");
	for (let i = 0; i < 12; i++)
		disc(
			cabin - 10 - i * 0.72,
			ground - 37 - i * 1.6,
			1 + Math.floor(i / 4),
			"#bec49328",
		);
	for (let i = 0; i < 17; i++) {
		block(-6 - i, -32 + i, 19 + i * 1.5, 1, roof);
		block(12 + i * 0.5, -32 + i, 2, 1, "#717143");
		block(-6 - i, -32 + i, 2 * i, 1, "#49351c");
		block(-7 - i, -32 + i, 3, 2, roof);
		block(-6 + i, -32 + i, 3, 2, "#897945");
	}
	block(-8, -23, 4, 4, amber);
	block(-9, -12, 7, 12, roof);
	for (const x of [-16, 1, 9]) {
		block(x - 1, -13, 7, 9, roof);
		block(x, -12, 5, 7, amber);
		block(x, -12, 5, 4, "#ffe695");
		block(x + 2, -12, 1, 7, wall);
		block(x, -9, 5, 1, wall);
	}
	const glow = ctx.createRadialGradient(
		cabin,
		ground - 9,
		0,
		cabin,
		ground - 9,
		28,
	);
	glow.addColorStop(0, "#f0a9364d");
	glow.addColorStop(1, "#f0a93600");
	block(-28, -37, 56, 56, glow);
	for (let x = 0; x < w; x++) {
		const d = Math.abs(x - mx);
		const y = Math.max(ground + 1, h - 6 - d * 0.36) + Math.sin(x * 0.16) * 2;
		rect(x, y, 1, h, "#16170e");
		rect(x, y - random() * 3, 1, 4, random() < 0.3 ? "#536334" : "#29371e");
		if (random() < 0.08 && (x < cabin - 28 || x > mx + 76))
			pine(x, y + 4, 30 + random() * 110, "#111a11", "#253720");
	}
	const shade = ctx.createLinearGradient(0, 0, mobile ? 0 : w, mobile ? h : 0);
	shade.addColorStop(0, "#14170fbd");
	shade.addColorStop(0.39, "#14170fce");
	shade.addColorStop(mobile ? 0.54 : 0.67, "#14170f00");
	rect(0, 0, w, h, shade);
	for (let i = 0; i < w * 0.13; i++) {
		const x = random() * w,
			y = h - random() * 32;
		disc(x, y, 2, "#c3c65a10");
		rect(x, y, 1, 1, random() < 0.55 ? "#dccc63" : "#858943");
	}
}
new ResizeObserver(draw).observe(canvas);
