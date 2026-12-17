// Pixel wordmark and the night marsh behind it.

// Each integer is one row of a glyph, read from the left; widths come from the widest row.
const glyphs = {
	S: [30, 51, 48, 30, 3, 3, 51, 30],
	l: [6, 6, 6, 6, 6, 6, 6, 3],
	o: [0, 0, 30, 51, 51, 51, 51, 30],
	p: [0, 0, 62, 51, 51, 51, 51, 62, 48, 48],
	W: [387, 387, 387, 403, 443, 511, 455, 198],
	r: [0, 0, 27, 30, 24, 24, 24, 24],
	d: [3, 3, 31, 51, 51, 51, 51, 31],
};
const heading = document.querySelector("h1");
let pen = 0;
let path = "";
for (const letter of heading.textContent) {
	const rows = glyphs[letter];
	const width = Math.max(...rows).toString(2).length;
	rows.forEach((row, y) => {
		for (let x = 0; x < width; x++)
			if (row & (1 << (width - x - 1))) path += `M${pen + x} ${y}h1v1h-1Z`;
	});
	pen += width + 1;
}
heading.setAttribute("aria-label", heading.textContent);
// Three stacked copies: a hard shadow, an amber underside lit by the cabin, and the face.
heading.innerHTML = `<svg aria-hidden="true" viewBox="0 0 ${pen - 1} 10.4" shape-rendering="crispEdges">
<defs><linearGradient id="face" x1="0" y1="0" x2="0" y2="8" gradientUnits="userSpaceOnUse">
<stop offset="0" stop-color="#f8f1d2"/><stop offset=".55" stop-color="#ece3b8"/><stop offset="1" stop-color="#cfd086"/></linearGradient></defs>
<path fill="#0a0e09" transform="translate(.35 1.25)" d="${path}"/>
<path fill="#8a6a2e" transform="translate(0 .55)" d="${path}"/>
<path fill="url(#face)" d="${path}"/></svg>`;

const canvas = document.querySelector("canvas");
const ctx = canvas.getContext("2d");
const back = document.createElement("canvas");
const front = document.createElement("canvas");
const still = matchMedia("(prefers-reduced-motion: reduce)");
let marsh = null;

function build() {
	const mobile = matchMedia("(max-width:760px)").matches;
	const pixel = mobile ? 2.2 : Math.max(2, canvas.clientHeight / 210);
	const w = Math.round(canvas.clientWidth / pixel);
	const h = Math.round(canvas.clientHeight / pixel);
	if (!w || !h) return;
	for (const c of [canvas, back, front]) {
		c.width = w;
		c.height = h;
	}
	const horizon = Math.round(h * (mobile ? 0.64 : 0.7));
	const cabinX = Math.round(w * (mobile ? 0.76 : 0.745));
	let seed = 1187;
	const random = () => {
		seed = (seed * 16807) % 2147483647;
		return seed / 2147483647;
	};
	let g = back.getContext("2d");
	const rect = (x, y, a, b, color) => {
		g.fillStyle = color;
		g.fillRect(Math.round(x), Math.round(y), Math.round(a), Math.round(b));
	};
	const disc = (x, y, r, color, squash = 1) => {
		for (let i = -r; i <= r; i++) {
			const half = Math.round(Math.sqrt(r * r - i * i) / squash);
			rect(x - half, y + i, half * 2 + 1, 1, color);
		}
	};

	// Sky, a faint band of stars, and amber haze over the cabin.
	const sky = g.createLinearGradient(0, 0, 0, horizon);
	sky.addColorStop(0, "#0a0f0b");
	sky.addColorStop(0.55, "#131d17");
	sky.addColorStop(1, "#2c3b2b");
	rect(0, 0, w, h, sky);
	const haze = g.createRadialGradient(cabinX, horizon, 2, cabinX, horizon, w * 0.3);
	haze.addColorStop(0, "#f0b24930");
	haze.addColorStop(1, "#f0b24900");
	rect(0, 0, w, horizon, haze);
	const dusk = g.createRadialGradient(w / 2, horizon, 4, w / 2, horizon, w * 0.42);
	dusk.addColorStop(0, "#9fb37a38");
	dusk.addColorStop(1, "#9fb37a00");
	rect(0, 0, w, horizon, dusk);
	for (let i = 0; i < (w * horizon) / 150; i++) {
		const x = random() * w;
		const y = random() * horizon * 0.92;
		rect(x, y, 1, 1, random() < 0.2 ? "#efeed8c0" : "#b6c99448");
	}
	for (let i = 0; i < w * 0.9; i++) {
		const t = random();
		const x = t * w;
		const y = horizon * (0.1 + t * 0.32) + (random() - 0.5) * 22 * random();
		rect(x, y, 1, 1, random() < 0.3 ? "#dfe3b850" : "#9fb08a26");
	}
	for (let i = 0; i < w / 60; i++) {
		const x = random() * w;
		const y = random() * horizon * 0.6;
		rect(x - 1, y, 3, 1, "#e2e0a0");
		rect(x, y - 1, 1, 3, "#e2e0a0");
	}

	// Two rows of distant round crowns, the near row darker, with mist between them.
	for (const [lift, color, r] of [
		[11, "#253529", 5],
		[4, "#18241b", 4],
	]) {
		for (let x = -4; x < w + 4; x += 2 + random() * r) {
			const y = horizon - lift - 3 * Math.sin(x * 0.04 + lift) - random() * 4;
			disc(x, y, Math.round(r * 0.6 + random() * r), color);
			rect(x - r, y, r * 2, horizon - y, color);
		}
		for (let i = 0; i < w / 6; i++)
			rect(random() * w, horizon - lift - 2 + random() * 6, 6 + random() * 30, 1, "#a8b88a14");
	}

	// The cabin on stilts: planked walls, two lit windows, a door left ajar and a lantern.
	const s = mobile ? 0.8 : 1;
	const c = (x, y, a, b, color) =>
		rect(cabinX + x * s, horizon + y * s, Math.max(1, a * s), Math.max(1, b * s), color);
	const glow = g.createRadialGradient(cabinX, horizon - 10, 0, cabinX, horizon - 10, 46);
	glow.addColorStop(0, "#f0a93640");
	glow.addColorStop(1, "#f0a93600");
	rect(cabinX - 50, horizon - 60, 100, 60, glow);
	for (const x of [-14, -5, 5, 13]) c(x, -6, 1, 6, "#0b0f0a");
	c(-17, -7, 34, 2, "#2a2214");
	c(-17, -8, 34, 1, "#4a3a21");
	c(-12, -21, 24, 13, "#2b2215");
	for (let y = -20; y < -8; y += 3) c(-12, y, 24, 1, "#4b3920");
	for (let i = 0; i < 11; i++) {
		c(-15 + i, -22 - i, 30 - i * 2, 1, "#121812");
		c(-15 + i, -22 - i, 2, 1, "#5f5a35");
	}
	c(5, -35, 3, 8, "#121812");
	for (let i = 0; i < 9; i++)
		disc(cabinX + (6 - i * 0.9) * s, horizon + (-38 - i * 2.2) * s, 1 + Math.floor(i / 3), "#bec49322");
	for (const x of [-9, 4]) {
		c(x - 1, -18, 7, 7, "#121812");
		c(x, -17, 5, 5, "#f0b249");
		c(x, -17, 5, 2, "#ffe49a");
		c(x + 2, -17, 1, 5, "#5b4120");
		c(x, -15, 5, 1, "#5b4120");
	}
	c(-2, -17, 4, 9, "#121812");
	c(-1, -16, 1, 8, "#f0b249");
	c(-16, -12, 1, 4, "#0b0f0a");
	c(-17, -13, 3, 2, "#ffd27a");
	disc(cabinX - 16 * s, horizon - 12 * s, 3, "#f0b24933");

	// Bald cypresses frame the open sky: flared trunks, flat crowns and hanging moss.
	function cypress(x, size, lean, toward) {
		const top = horizon - size;
		for (let y = top; y < horizon + 2; y++) {
			const t = (y - top) / size;
			const half = 1 + size * 0.012 + Math.pow(t, 6) * size * 0.07;
			const cx = x + lean * (1 - t) * size * 0.08;
			rect(cx - half, y, half * 2, 1, "#060906");
			if (random() < 0.35) rect(cx + toward * half - (toward > 0 ? 1 : 0), y, 1, 1, "#22301d");
		}
		const pads = 6 + Math.round(size / 18);
		for (let i = 0; i < pads; i++) {
			const t = 0.04 + (i / pads) * 0.62 + random() * 0.05;
			const y = top + size * t;
			const cx = x + lean * (1 - t) * size * 0.08;
			const reach = size * (0.1 + t * 0.32) * (0.6 + random() * 0.5);
			const dir = i % 2 ? 1 : -1;
			const ex = cx + dir * reach;
			for (let j = 0; j < reach; j++)
				rect(cx + dir * j, y - j * 0.25, 1, 2, "#060906");
			const rx = 4 + reach * 0.55;
			const ry = Math.max(2, rx * 0.28);
			for (let k = 0; k < 5; k++) {
				const px = ex + (random() - 0.5) * rx;
				const py = y - reach * 0.25 + (random() - 0.5) * ry;
				for (let row = -ry; row <= ry; row++) {
					const span = rx * Math.sqrt(1 - (row / (ry + 0.5)) ** 2) * (0.8 + random() * 0.3);
					rect(px - span, py + row, span * 2, 1, "#070b07");
					if (row < -ry + 2 && random() < 0.45)
						rect(px - span + random() * span * 2, py + row, 1 + random() * 3, 1, "#2a3a22");
				}
				for (let m = 0; m < rx * 0.7; m++)
					rect(px - rx * 0.8 + random() * rx * 1.6, py + ry, 1, 2 + random() * ry * 3, random() < 0.25 ? "#1b2919" : "#0a110a");
			}
		}
	}
	const big = h * (mobile ? 0.98 : 1.06);
	if (mobile) {
		cypress(w * 0.05, big, -1, 1);
		cypress(w * 0.95, big * 0.92, 1, -1);
	} else {
		cypress(w * 0.045, big, -1, 1);
		cypress(w * 0.15, big * 0.62, 1, 1);
		cypress(w * 0.955, big * 1.02, 1, -1);
		cypress(w * 0.87, big * 0.55, -1, -1);
	}
	rect(0, horizon, w, h - horizon, "#0d1410");

	// Foreground: banks, lily pads, reeds and cattails, drawn over the reflected water.
	g = front.getContext("2d");
	const bank = Math.max(26, w * (mobile ? 0.16 : 0.2));
	for (let x = 0; x < w; x++) {
		const d = Math.min(x, w - x);
		if (d > bank) continue;
		const y = horizon + 1 + Math.pow(d / bank, 1.7) * (h - horizon) + Math.sin(x * 0.3) * 1.5;
		rect(x, y, 1, h - y, "#0a0f0a");
		rect(x, y, 1, 1, random() < 0.4 ? "#2a3a22" : "#172316");
	}
	for (let i = 0; i < w / 18; i++) {
		const x = bank * 0.6 + random() * (w - bank * 1.2);
		const y = horizon + 3 + random() * (h - horizon - 6);
		const r = 2 + Math.round(random() * 3 * ((y - horizon) / (h - horizon) + 0.4));
		disc(x, y, r, "#16231a", 0.45);
		rect(x - r * 1.6, y - 1, r * 2.2, 1, "#33462a");
		rect(x, y - r * 0.2, 1, 1, "#0d1410");
		if (random() < 0.25) rect(x - 1, y - 1, 2, 1, "#e9e0c4");
	}
	for (let i = 0; i < w * 0.9; i++) {
		// Most reeds stand near the banks; a few wade out into open water.
		const edge = random() < 0.85;
		const side = random() < 0.5 ? 0 : 1;
		const x = edge
			? side
				? w - random() * bank * 1.4
				: random() * bank * 1.4
			: random() * w;
		const d = Math.min(x, w - x);
		const base = edge
			? Math.min(h, horizon + 2 + Math.pow(Math.max(0, d) / bank, 1.7) * (h - horizon))
			: horizon + 4 + random() * (h - horizon - 4);
		const tall = (edge ? 14 + random() * 44 : 5 + random() * 12) * (mobile ? 0.75 : 1);
		const bend = (random() - 0.5) * 0.5;
		const color = random() < 0.35 ? "#1f2d1b" : "#0d150d";
		for (let y = 0; y < tall; y++)
			rect(x + bend * y * y * 0.04, base - y, 1, 1, color);
		const tx = x + bend * tall * tall * 0.04;
		if (random() < 0.3) {
			rect(tx - 1, base - tall + 2, 2, 5, "#3a2816");
			rect(tx - 1, base - tall + 2, 1, 4, "#5a3d1e");
		} else if (random() < 0.4) {
			for (let k = 0; k < 6; k++) rect(tx + k * Math.sign(bend || 1), base - tall + k * 0.6, 1, 1, color);
		}
	}

	// Fireflies hover over the reeds, the banks and the water in front of the trees.
	const flies = [];
	for (let i = 0; i < (mobile ? 28 : 64); i++) {
		const nearEdge = random() < 0.6;
		const x = nearEdge
			? random() < 0.5
				? random() * w * 0.28
				: w - random() * w * 0.28
			: random() * w;
		flies.push({
			x,
			y: horizon - h * 0.28 + random() * (h * 0.28 + (h - horizon) * 0.9),
			phase: random() * 6.28,
			speed: 0.6 + random() * 1.3,
			drift: 3 + random() * 8,
		});
	}
	marsh = { w, h, horizon, cabinX, flies, s };
	paint(performance.now());
}

function paint(now) {
	if (!marsh) return;
	const { w, h, horizon, cabinX, flies, s } = marsh;
	const t = now / 1000;
	ctx.drawImage(back, 0, 0);

	// The water mirrors everything above the horizon, rippling more toward the viewer.
	for (let i = 0; i < h - horizon; i++) {
		const src = horizon - 1 - Math.round(i * 1.15);
		if (src < 0) break;
		const dx = Math.round(Math.sin(i * 0.9 + t * 1.6) * (0.4 + i * 0.035));
		ctx.drawImage(back, 0, src, w, 1, dx, horizon + i, w, 1);
	}
	const tint = ctx.createLinearGradient(0, horizon, 0, h);
	tint.addColorStop(0, "#0e1712a0");
	tint.addColorStop(1, "#0a100ce6");
	ctx.fillStyle = tint;
	ctx.fillRect(0, horizon, w, h - horizon);
	ctx.fillStyle = "#c9d6a018";
	ctx.fillRect(0, horizon, w, 1);

	// Amber glints under the windows, broken into short dashes that slide with the ripples.
	for (let i = 0; i < (h - horizon) * 0.9; i++) {
		const y = horizon + 2 + i;
		const k = Math.sin(i * 12.9898 + Math.floor(t * 3) * 0.7) * 43758.5453;
		const r = k - Math.floor(k);
		if (r < 0.45) continue;
		const spread = 4 + i * 0.25;
		const x = cabinX + (r - 0.72) * spread * 2 * s;
		ctx.fillStyle = r > 0.85 ? "#ffd27acc" : "#f0b24966";
		ctx.fillRect(Math.round(x), y, Math.round(1 + r * 5), 1);
	}

	ctx.drawImage(front, 0, 0);

	for (const fly of flies) {
		const lit = Math.max(0, Math.sin(t * fly.speed + fly.phase)) ** 3;
		if (lit < 0.04) continue;
		const x = Math.round(fly.x + Math.sin(t * 0.4 + fly.phase) * fly.drift);
		const y = Math.round(fly.y + Math.cos(t * 0.3 + fly.phase * 2) * fly.drift * 0.5);
		ctx.fillStyle = `rgba(232,226,120,${lit * 0.1})`;
		ctx.fillRect(x - 2, y - 2, 5, 5);
		ctx.fillStyle = `rgba(236,232,140,${lit * 0.3})`;
		ctx.fillRect(x - 1, y, 3, 1);
		ctx.fillRect(x, y - 1, 1, 3);
		ctx.fillStyle = `rgba(250,246,190,${lit})`;
		ctx.fillRect(x, y, 1, 1);
		const mirror = 2 * horizon - y;
		if (y < horizon && mirror < h) {
			ctx.fillStyle = `rgba(232,226,120,${lit * 0.35})`;
			ctx.fillRect(x, mirror, 1, 1);
		}
	}
}

// Animate at a gentle frame rate, only while the header is on screen and motion is welcome.
let visible = true;
let last = 0;
function loop(now) {
	requestAnimationFrame(loop);
	if (!visible || document.hidden || still.matches || now - last < 66) return;
	last = now;
	paint(now);
}
new IntersectionObserver(([entry]) => (visible = entry.isIntersecting)).observe(canvas);
new ResizeObserver(build).observe(canvas);
requestAnimationFrame(loop);
