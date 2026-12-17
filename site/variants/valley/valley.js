// Paint in whole pixels so the masonry and train windows stay crisp on resize.
const canvas = document.querySelector("canvas");
const ctx = canvas.getContext("2d");
function paint() {
	const phone = canvas.clientWidth <= 680;
	const h = (canvas.height = phone ? 136 : 112);
	const w = (canvas.width = Math.round(
		(h * canvas.clientWidth) / canvas.clientHeight,
	));
	const sun = Math.round(w * (phone ? 0.74 : 0.69));
	const horizon = phone ? 82 : 56;
	const rail = h - (phone ? 32 : 41);
	let seed = 446;
	function rand(n) {
		seed = (seed * 16807) % 2147483647;
		return Math.floor((seed / 2147483647) * n);
	}
	function box(x, y, a, b, color) {
		ctx.fillStyle = color;
		ctx.fillRect(Math.floor(x), Math.floor(y), a, b);
	}
	function gradient(g, stops) {
		for (const [at, color] of stops) g.addColorStop(at, color);
		return g;
	}
	const sky = gradient(
		ctx.createRadialGradient(sun, horizon, 5, sun, horizon, w * 0.48),
		[
			[0, "#ffd28a"],
			[0.18, "#cf936b"],
			[0.43, "#7c7960"],
			[0.72, "#414e41"],
			[1, "#222e27"],
		],
	);
	box(0, 0, w, h, sky);
	box(
		0,
		0,
		w,
		h,
		gradient(ctx.createLinearGradient(0, 0, 0, horizon), [
			[0, "#101912f7"],
			[0.38, "#18251edb"],
			[0.85, "#29352b00"],
		]),
	);
	for (let i = 0; i < w / 8; i++) {
		const x = rand(w),
			y = rand(horizon * 0.77);
		box(x, y, 1, 1, "#ffecae80");
		if (i % 11 === 0) {
			box(x - 1, y, 3, 1, "#ffefb055");
			box(x, y - 1, 1, 3, "#ffefb055");
		}
	}
	const radius = phone ? 10 : 13;
	for (let y = -radius; y <= radius; y++) {
		const r = Math.round(Math.sqrt(radius * radius - y * y));
		box(sun - r, horizon - 7 + y, 2 * r + 1, 1, "#fff4b5");
	}
	for (let i = 0; i < w / 10; i++) {
		const x = sun + rand(w * 0.65) - w * 0.325,
			y = horizon - 25 + rand(34);
		for (let j = 0; j < 6; j++)
			box(x + rand(30), y + rand(4), rand(29), 1, "#ffe0a32c");
	}
	function fir(x, base, size, ink, light) {
		box(x, base - size, 1, size, ink);
		for (let i = 3; i < size * 0.9; i++) {
			const spread = Math.floor(i * 0.21 * (1 - (i % 5) * 0.12));
			box(x - spread, base - size + i, spread * 2 + 1, 1, ink);
			if (rand(3))
				box(x + (x < sun ? spread : -spread), base - size + i, 1, 1, light);
		}
	}
	// The ridges converge under the sun, leaving the lower pass full of mist.
	function ridge(depth, steepness, ink, light, trees) {
		let noise = 0;
		for (let x = 0; x < w; x++) {
			noise = noise * 0.94 + (rand(5) - 2) * 0.5;
			const d = Math.abs(x - sun);
			const y = Math.floor(
				rail +
					depth -
					Math.min(74, d * steepness) +
					noise +
					5 * Math.sin(x * 0.045 + depth) +
					2 * Math.sin(x * 0.124),
			);
			box(x, y, 1, h, ink);
			box(x, y, 1, rand(5), light);
			if (trees && !rand(3)) fir(x, y + 3, 5 + rand(trees), ink, light);
		}
	}
	ridge(-6, 0.32, "#a28660", "#b89a6b", 0);
	ridge(4, 0.29, "#747353", "#84805b", 0);
	ridge(15, 0.28, "#4e5d49", "#60694e", 6);
	box(
		0,
		rail - 15,
		w,
		54,
		gradient(ctx.createLinearGradient(0, rail - 15, 0, rail + 34), [
			[0, "#ffd89000"],
			[1, "#eabd79"],
		]),
	);
	ridge(38, 0.29, "#324537", "#45533d", 13);

	const stone = "#25281e";
	for (let x = sun - 14; x < w + 28; x += 28) arch(x);
	for (let x = sun - 42; x >= -28; x -= 28) arch(x);
	function arch(x) {
		for (let i = 0; i < 28; i++) {
			const d = i - 14;
			const drop =
				Math.abs(d) > 11 ? 50 : 18 - Math.round(Math.sqrt(121 - d * d));
			box(x + i, rail, 1, drop, stone);
			box(x + i, rail + drop - 2, 1, 2, "#48432c");
			if (i === 2) box(x + i, rail + 17, 1, 29, "#605136");
		}
		box(x - 4, rail + 16, 8, 2, "#343427");
		for (let i = 0; i < 12; i++)
			box(x - 2 + rand(4), rail + 19 + rand(22), 2, 1, "#3f3927");
	}
	box(0, rail, w, 1, "#171b15");
	box(0, rail + 1, w, 1, "#8f7344");
	box(0, rail + 4, w, 1, "#564c32");

	// Locomotive, coaches and a trail of steam.
	const front = sun + (phone ? 9 : 30);
	const dark = "#171c17";
	for (let i = 0; i < 3; i++) {
		const x = front - 48 - 29 * i;
		box(x, rail - 9, 27, 8, dark);
		box(x + 1, rail - 10, 25, 1, "#503c27");
		box(x, rail - 4, 27, 2, "#92482c");
		box(x + 2, rail - 1, 27, 1, dark);
		for (let j = 0; j < 6; j++)
			box(x + 2 + j * 4, rail - 7, 3, 2, rand(4) ? "#ffdc79" : "#e49045");
	}
	box(front - 20, rail - 7, 20, 7, dark);
	box(front - 20, rail - 10, 8, 5, dark);
	box(front - 21, rail - 11, 10, 1, dark);
	box(front - 18, rail - 8, 4, 3, "#ffd268");
	box(front - 5, rail - 10, 3, 4, dark);
	box(front - 6, rail - 11, 5, 2, dark);
	box(front - 19, rail - 3, 19, 1, "#ab5a32");
	box(front - 1, rail - 6, 2, 2, "#fff9b1");
	for (let i = 0; i < 48; i++) {
		const y = rail - 13 - Math.sqrt(i) * 1.8;
		box(front - 5 - i, y - rand(5), 3 + rand(6), 2 + rand(4), "#fff5ce39");
	}

	ridge(54, phone ? 0.39 : 0.26, "#1b2b20", "#283c29", 22);
	ridge(74, phone ? 0.49 : 0.29, "#121c15", "#1c2b1b", 36);
	const shade = ctx.createLinearGradient(0, 0, w, 0);
	box(
		0,
		0,
		w,
		h,
		gradient(shade, [
			[0, "#11170feb"],
			[0.24, "#11170fb0"],
			[0.53, "#11170f00"],
		]),
	);
	if (!phone)
		box(
			0,
			0,
			w,
			46,
			gradient(ctx.createLinearGradient(0, 0, 0, 46), [
				[0, "#10180dda"],
				[0.5, "#10180d99"],
				[1, "#10180d00"],
			]),
		);
	if (phone)
		box(
			0,
			0,
			w,
			90,
			gradient(ctx.createLinearGradient(0, 0, 0, 72), [
				[0, "#13190eee"],
				[0.65, "#13190eab"],
				[1, "#13190e00"],
			]),
		);
	box(
		0,
		h - 12,
		w,
		12,
		gradient(ctx.createLinearGradient(0, h - 12, 0, h), [
			[0, "#15170e00"],
			[1, "#15170e"],
		]),
	);
}
new ResizeObserver(paint).observe(canvas);
