// Draws the pictures shown when a link to the site is shared (site/previews/): one for the
// landing page, one for each section of the book, and the icon for a phone's home screen.
// They use the book's art and its choice of scene for each section, so run it after
// `just generate-docs-art`. Runs in web/ for its Playwright: `just generate-previews`.
import { mkdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const { chromium } = createRequire(join(process.cwd(), "package.json"))("playwright");
const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const out = join(root, "site/previews");
const read = (path) => readFileSync(join(root, path), "utf8");
const ORIGIN = "http://site.invalid/";

// 2:1 is what GitHub asks for; the others crop a few pixels off the sides.
const [WIDTH, HEIGHT] = [1280, 640];
const LOGO = read("site/index.html").match(/<svg viewBox="0 0 22 20"[\s\S]*?<\/svg>/)[0];

/** Where each section looks in the scene, from the book's stylesheet; the moon if nowhere. */
const css = read("docs/theme/slopworld.css");
const spots = new Map(
  [...css.matchAll(/\[data-section="([\w-]+)"\] \.scene \{ --sx: (\d+); --sy: (\d+); \}/g)].map((m) => [
    m[1],
    [Number(m[2]), Number(m[3])],
  ]),
);
const MOON = [505, 118];
// The book shows only the tower's legs, and here the title would cover the workbench beside them.
spots.set("sandbox", [662, 156]);

/** The book's sections in order: directory and name. */
const sections = [...read("docs/src/SUMMARY.md").matchAll(/^- \[(.+)\]\(\)\n\s+- \[.*\]\(([\w-]+)\//gm)].map((m) => [m[2], m[1]]);

const cards = [
  { file: "landing", title: "Run agents on<br>your terms.<br>Stay in the loop.", size: 84, scale: 2, spot: [576, 215], at: [0.6, 0.52] },
  { file: "introduction", title: "Documentation", docs: true, size: 112, scale: 2, spot: [640, 200], at: [0.74, 0.44], way: 0 },
  ...sections.map(([file, title], i) => ({
    file,
    title,
    docs: true,
    size: 112,
    scale: 4,
    spot: spots.get(file) ?? MOON,
    at: [0.76, 0.42],
    way: (i + 1) / sections.length,
  })),
];

const STYLE = `
  @font-face { font-family: Grotesk; src: url(site/fonts/spacegrotesk-400-700.woff2); font-weight: 400 700; }
  @font-face { font-family: Jet; src: url(site/fonts/jetbrains-mono-bold.woff2); font-weight: 700; }
  * { box-sizing: border-box; margin: 0; }
  body { position: relative; width: ${WIDTH}px; height: ${HEIGHT}px; overflow: hidden; background: #11150f; color: #f0e8c8; font-family: Grotesk; }
  canvas { position: absolute; left: 0; top: 0; width: 100%; height: 100%; image-rendering: pixelated; }
  .brand { position: absolute; left: 64px; top: 52px; display: flex; align-items: center; gap: 18px; font: 700 42px/1 Jet; letter-spacing: -1px; text-shadow: 0 2px 0 #0b110f; }
  .brand svg { width: 66px; color: #b8bb5c; }
  .brand b { margin-left: 8px; padding: 9px 14px 10px; background: #e5c75f; color: #14150a; font-size: 28px; letter-spacing: 0; text-shadow: none; box-shadow: 4px 4px 0 #0b110f; }
  h1 { position: absolute; left: 60px; bottom: 72px; font-weight: 700; line-height: 1.02; letter-spacing: -0.03em; text-shadow: 0 4px 0 #0b110f, 0 0 28px #0b110fcc; }
  .docs { bottom: 122px; }
  .trail { position: absolute; left: 64px; right: 64px; bottom: 44px; height: 6px; background: #4a4526; }
  .trail i { position: absolute; inset: 0 auto 0 0; background: #e5c75f; }
  .trail span { position: absolute; bottom: 2px; width: 88px; height: 76px; background: url(docs/src/images/theme/hauler.webp) 0 0 / 1056px 76px; image-rendering: pixelated; }
`;

function html({ title, docs, size, way }) {
  // The hauler's own width stays on the trail.
  const x = way === undefined ? 0 : Math.round((way * (WIDTH - 128 - 88)) / 2) * 2;
  const trail = way === undefined ? "" : `<div class="trail"><i style="width:${x + 44}px"></i><span style="left:${x}px"></span></div>`;
  return `<!doctype html><base href="${ORIGIN}"><style>${STYLE}</style>
    <canvas></canvas>
    <div class="brand">${LOGO}<span>SlopWorld</span>${docs ? "<b>Docs</b>" : ""}</div>
    <h1${docs ? ' class="docs"' : ""} style="font-size:${size}px">${title}</h1>${trail}`;
}

/** Paints the crop and its shade in the scene's own pixels, so the shade is pixel art too. */
async function paint({ scale, spot, at }) {
  const picture = new Image();
  picture.src = "docs/src/images/theme/scene.webp";
  await picture.decode();
  const canvas = document.querySelector("canvas");
  const [w, h] = [canvas.width, canvas.height] = [innerWidth / scale, innerHeight / scale];
  const ctx = canvas.getContext("2d");
  const clamp = (v, max) => Math.round(Math.min(Math.max(v, 0), max));
  ctx.drawImage(picture, -clamp(spot[0] - w * at[0], picture.width - w), -clamp(spot[1] - h * at[1], picture.height - h));
  const shade = (gradient, stops) => {
    for (const [stop, color] of stops) gradient.addColorStop(stop, color);
    ctx.fillStyle = gradient;
    ctx.fillRect(0, 0, w, h);
  };
  shade(ctx.createLinearGradient(0, 0, w * 0.7, 0), [[0, "#0b110fd0"], [1, "#0b110f00"]]);
  shade(ctx.createLinearGradient(0, h * 0.45, 0, h), [[0, "#0b110f00"], [1, "#0b110fe8"]]);
  // Fewer shades, for a smaller file.
  const data = ctx.getImageData(0, 0, w, h);
  data.data.forEach((v, i) => (data.data[i] = i % 4 === 3 ? 255 : Math.min(255, Math.round(v / 6) * 6)));
  ctx.putImageData(data, 0, 0);
  await document.fonts.ready;
}

const browser = await chromium.launch();
const page = await browser.newPage({ viewport: { width: WIDTH, height: HEIGHT } });
let current = "";
await page.route("**/*", (route) => {
  const { origin, pathname } = new URL(route.request().url());
  if (`${origin}/` !== ORIGIN) return route.abort();
  if (pathname === "/") return route.fulfill({ contentType: "text/html", body: current });
  return route.fulfill({ path: join(root, decodeURIComponent(pathname)) });
});

mkdirSync(out, { recursive: true });
async function shoot(name) {
  const bytes = await page.screenshot({ path: join(out, name) });
  console.log(`${name}: ${bytes.length} bytes`);
}
for (const card of cards) {
  current = html(card);
  await page.goto(ORIGIN);
  await page.evaluate(paint, card);
  await shoot(`${card.file}.png`);
}

await page.setViewportSize({ width: 180, height: 180 });
current = `<!doctype html><style>body { margin: 0; height: 180px; display: grid; place-items: center; background: #11150f }
  img { width: 128px }</style><img src="docs/src/images/slopworld.png">`;
await page.goto(ORIGIN);
await shoot("../apple-touch-icon.png");
await browser.close();
