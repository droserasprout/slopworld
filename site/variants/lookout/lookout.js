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

// Draw at a fixed pixel pitch relative to the height of the landscape.
const canvas = document.querySelector("canvas");
const ctx = canvas.getContext("2d");
function paint() {
	const mobile = matchMedia("(max-width:760px)").matches;
	const h = (canvas.height = mobile ? 266 : 168);
	const w = (canvas.width = Math.round(
		(canvas.clientWidth * h) / canvas.clientHeight,
	));
	const tower = Math.round(w * (mobile ? 0.68 : 0.764));
	let seed = 721;
	function rand() {
		seed = (seed * 16807) % 2147483647;
		return seed / 2147483647;
	}
	function box(color, x, y, width = 1, height = 1) {
		ctx.fillStyle = color;
		ctx.fillRect(
			Math.round(x),
			Math.round(y),
			Math.round(width),
			Math.round(height),
		);
	}
	function line(color, x, y, u, v, size = 1) {
		const length = Math.max(Math.abs(x - u), Math.abs(y - v));
		for (let i = 0; i <= length; i++)
			box(
				color,
				x + ((u - x) * i) / length,
				y + ((v - y) * i) / length,
				size,
				size,
			);
	}
	function glow(x, y, r, color) {
		const light = ctx.createRadialGradient(x, y, 0, x, y, r);
		light.addColorStop(0, color);
		light.addColorStop(1, "transparent");
		box(light, x - r, y - r, r * 2, r * 2);
	}
	ctx.translate(0, h - 168);
	const sky = ctx.createLinearGradient(0, mobile ? 23 : 0, 0, 117);
	["#121e20", "#273d3d", "#6d7760", "#de9c61", "#ffcf7f"].forEach((c, i) =>
		sky.addColorStop(i / 4, c),
	);
	box(sky, 0, 168 - h, w, h);
	for (let i = 0; i < w / 3; i++) {
		const x = rand() * w,
			y = 168 - h + rand() * (h - 107);
		if (mobile ? y < 26 : y < 29 && x > w * 0.62) continue;
		box("#ffe6ab99", x, y);
		if (rand() < 0.09) {
			box("#fff0bf77", x - 1, y, 3);
			box("#fff0bf77", x, y - 1, 1, 3);
		}
	}
	const moon = tower - (mobile ? 72 : Math.min(w * 0.17, 105));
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
	// Layered ridges, with broken streaks of light on the western faces.
	for (let layer = 0; layer < 3; layer++) {
		const colors = ["#978064", "#626553", "#384b41"];
		let noise = 0;
		for (let x = 0; x < w; x++) {
			noise = noise * 0.94 + rand() * 2 - 1;
			const k = x - tower + layer * 62;
			const y = Math.round(
				88 + 16 * layer + 12 * Math.cos(k / 29) + 5 * Math.sin(k / 10) + noise,
			);
			box(colors[layer], x, y, 1, 170 - y);
			if (Math.sin(k / 29) > 0) box("#ffdc942b", x, y, 1, rand() * 7);
			if (layer > 0 && rand() < 0.65)
				box(colors[layer], x, y - rand() * layer * 3, 1, 8);
		}
		const fog = ctx.createLinearGradient(
			0,
			81 + layer * 16,
			0,
			119 + layer * 16,
		);
		fog.addColorStop(0, "#ffe3a100");
		fog.addColorStop(1, "#ffe3a166");
		box(fog, 0, 74, w, 100);
	}
	function pine(x, y, height, color, lit) {
		const top = y - height;
		box(color, x, top, 1, height);
		for (let i = 3; i < height * 0.94; i += Math.ceil(height / 14)) {
			const radius = 1 + Math.sqrt(i * height) * (0.13 + rand() * 0.09);
			box(
				color,
				x - radius * 0.56,
				top + i + 3,
				radius * 1.12,
				Math.ceil(height / 10),
			);
			for (const side of [-1, 1]) {
				for (let j = 0; j < radius; j++) {
					const end = top + i + j * 0.48 + rand() * 2;
					box(color, x + j * side, end, 1, 2 + rand() * height * 0.07);
					if (side === -1 && rand() < 0.08) box(lit, x - j, end);
				}
			}
		}
	}
	for (let x = 0; x < w; x += 4)
		pine(
			x,
			161,
			17 + 12 * Math.cos(x / 25) + rand() * 24,
			"#293e33",
			"#545b37",
		);
	ctx.save();
	ctx.translate(tower, 0);
	const dark = "#231f19",
		wood = "#553b24",
		edge = "#b77138";
	// Trestle and switchback stair flights.
	for (let level = 0; level < 3; level++) {
		const y = 80 + level * 22,
			r = 13 + level * 2;
		line(dark, -r, y, r + 2, y + 22, 2);
		line(dark, r, y, -r - 2, y + 22, 2);
		box(dark, -r - 4, y + 21, r * 2 + 9, 3);
		box(edge, -r - 4, y + 21, r + 4);
		const side = level % 2 ? 1 : -1;
		for (let j = 0; j < 22; j++) box(wood, (j - 11) * side, y + j, 4, 2);
		line(dark, -11 * side, y - 5, 11 * side, y + 17);
	}
	for (const side of [-1, 1]) {
		line(dark, side * 13 - 1, 79, side * 20 - 1, 153, 4);
		line(wood, side * 13 - 1, 79, side * 20 - 1, 153);
		line(dark, side * 21, 79, side * 14, 90, 2);
	}
	box(dark, -16, 60, 33, 18);
	box(wood, -15, 71, 31, 6);
	for (let i = -14; i < 15; i += 5) {
		box("#ffac36", i, 62, 4, 8);
		box(i < 5 ? "#fff5a3" : "#ffcf51", i, 63, 4, 5);
		box(edge, i, 71, 4);
	}
	box(dark, -22, 77, 45, 3);
	box(edge, -22, 77, 36);
	for (let x = -21; x <= 21; x += 6) box(dark, x, 71, 1, 7);
	box(dark, -22, 71, 45);
	box(dark, -20, 59, 41, 2);
	for (let j = 0; j < 8; j++) {
		box(dark, -j * 2 - 4, 51 + j, 9 + j * 4);
		box(wood, -j * 2 - 4, 51 + j, 5 + j);
		box(edge, -j * 2 - 4, 51 + j, 2);
	}
	box(dark, 8, 35, 1, 22);
	box(dark, 5, 42, 7);
	box(dark, -12, 49, 3, 8);
	glow(8, 35, 7, "#ff5722aa");
	box("#ff8845", 8, 35);
	glow(-3, 66, 37, "#ff801459");
	glow(-6, 66, 16, "#ffb21677");
	box("#fffbd3", -8, 64, 3, 4);
	ctx.restore();
	// Silhouette the spur under the tower against the valley.
	for (let x = 0; x < w; x++) {
		const y =
			Math.min(161, 139 + Math.abs(x - tower) * 0.26) +
			Math.sin(x / 8) * 2 +
			rand() * 3;
		box("#17251e", x, y, 1, 45);
		if (Math.abs(x - tower) > 23 && rand() < 0.12)
			pine(x, y + 6, 9 + rand() * 39, "#17251e", "#575336");
	}
	for (const [offset, height] of [
		[12, 92],
		[31, 68],
		[48, 48],
	]) {
		pine(w - offset, 165, height, "#101a14", "#36412b");
		if (mobile) pine(offset - 7, 168, height - 14, "#101a14", "#36412b");
	}
	const shade = ctx.createLinearGradient(0, 0, w, 0);
	shade.addColorStop(0, "#101810fc");
	shade.addColorStop(0.4, "#101810ef");
	shade.addColorStop(0.67, "#10181000");
	if (!mobile) box(shade, 0, 0, w, 168);
	for (let x = 0; x < w; x += 9 + rand() * 9) {
		const distance = Math.min(x, w - x);
		const height =
			21 + (mobile ? 72 : 91) * Math.exp(-distance / (mobile ? 17 : 39));
		pine(x, 183, height * (0.68 + rand() * 0.61), "#101a14", "#293825");
	}
	for (let i = 0; i < w / 8; i++) {
		const x = rand() * w,
			y = 130 + rand() * 32;
		if (Math.abs(x - tower) < 25) continue;
		glow(x, y, 4, "#d7dd4444");
		box("#dbdf77aa", x, y);
	}
	const fade = ctx.createLinearGradient(0, 145, 0, 168);
	fade.addColorStop(0, "#16170e00");
	fade.addColorStop(1, "#16170e");
	box(fade, 0, 145, w, 23);
}
new ResizeObserver(paint).observe(canvas);
