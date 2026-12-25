// Draws the book's pixel art with the landing page's own code, so the two stay one picture:
// a still of the scene, the round gold markers of pins.js, and a hauler's walk cycle.
// Runs in web/ for its Playwright: `just generate-docs-art`.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const { chromium } = createRequire(join(process.cwd(), "package.json"))("playwright");
const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const out = join(root, "docs/src/images/theme");
const ORIGIN = "http://landing.invalid/";

/** Icons of the Introduction's feature cards that no pin has, in the pins' format. */
const FEATURES = {
  Worktrees: ["##.....##", "##.....##", ".#.....#.", ".#....##.", ".#...##..", ".#####...", ".#.......", "##.......", "##......."],
  Sandbox: ["#########", "#...#...#", "#...#...#", "#...#...#", "#########", ".#..#..#.", ".#..#..#.", "..#.#.#..", "...###..."],
  Files: ["..###....", ".#...#...", "#.....#..", "#.....#..", "#.....#..", ".#...#...", "..#####..", "......##.", ".......##"],
  Flows: ["###......", "#.####...", "###..#...", ".....#...", "...#####.", "...#...#.", "...#####.", ".....#...", ".....##.."],
  Inbox: ["....#....", "....#....", "..#####..", "...###...", "#...#...#", "#.......#", "####.####", "#..###..#", "#########"],
  Themes: ["..#####..", ".#.....#.", "#..#.#..#", "#.......#", "#.#...###", "#.....#..", "#..#..##.", ".#.....#.", "..#####.."],
};
/** The sheet's order; slopworld.css picks a marker by its place here. The first is blank,
 * for step numbers. */
const MARKERS = ["", "Worktrees", "Sandbox", "Files", "Board", "Workers", "Flows", "Inbox", "Themes", "Jukebox"];

const browser = await chromium.launch();
const page = await browser.newPage();
// The scene keeps its brushes to itself: hand them out as it is served.
const EXTRA = {
  "afterhours/forest.js": "\nwindow.brushes = { canvas, ctx, box, line, oval, glow, body, helmet, beam: () => {} };",
  "afterhours/crew.js": "\nwindow.haul = haul;",
};
await page.route("**/*", async (route) => {
  const url = new URL(route.request().url());
  if (!url.href.startsWith(ORIGIN)) return route.abort();
  const path = url.pathname.slice(1).replace(/(^|\/)$/, "$1index.html");
  // The demo is a build output, and not in the picture.
  if (path.startsWith("app/")) return route.fulfill({ body: "" });
  const file = join(root, "site", path);
  if (!EXTRA[path]) return route.fulfill({ path: file });
  return route.fulfill({ contentType: "text/javascript", body: readFileSync(file, "utf8") + EXTRA[path] });
});

mkdirSync(out, { recursive: true });
/** Writes a canvas data: URL; WebP at quality 1 is lossless in Chromium. */
function save(name, url) {
  const bytes = Buffer.from(url.split(",")[1], "base64");
  writeFileSync(join(out, name), bytes);
  console.log(`${name}: ${bytes.length} bytes`);
}

await page.goto(ORIGIN);
save(
  "markers.webp",
  await page.evaluate(
    ([names, extra]) => {
      Object.assign(ICONS, extra);
      const sheet = document.createElement("canvas");
      sheet.width = SIZE * names.length;
      sheet.height = SIZE;
      names.forEach((name, i) => {
        const one = document.createElement("canvas");
        marker(one, false, name);
        sheet.getContext("2d").drawImage(one, i * SIZE, 0);
      });
      return sheet.toDataURL("image/webp", 1);
    },
    [MARKERS, FEATURES],
  ),
);

await page.goto(`${ORIGIN}afterhours/?hollow&still`);
await page.waitForFunction("window.renderFrame && window.haul");
save(
  "scene.webp",
  await page.evaluate(() => {
    // The moment with the most of the crew on the trail and nobody on their face.
    renderFrame(0.2);
    // Fewer shades, evenly: half the size, and the glows still look round.
    const { canvas, ctx } = brushes;
    const picture = ctx.getImageData(0, 0, canvas.width, canvas.height);
    picture.data.forEach((v, i) => (picture.data[i] = i % 4 === 3 ? 255 : Math.min(255, Math.round(v / 6) * 6)));
    ctx.putImageData(picture, 0, 0);
    return canvas.toDataURL("image/webp", 1);
  }),
);
save(
  "hauler.webp",
  await page.evaluate(() => {
    // A 24-pixel stride in 12 frames, on level ground, facing right.
    const [W, H, FRAMES] = [44, 38, 12];
    const { canvas, ctx } = brushes;
    const width = 320;
    const sheet = document.createElement("canvas");
    sheet.width = W * FRAMES;
    sheet.height = H;
    for (let i = 0; i < FRAMES; i++) {
      ctx.clearRect(0, 0, canvas.width, canvas.height);
      // Hauler 2 carries a crate and never trips; its phase starts at 0.84. x = distance - 32.
      const distance = 192 + i * 2;
      haul(distance / (width + 64) - 0.84 + 1, 2, brushes, width, () => 204);
      sheet.getContext("2d").drawImage(canvas, distance - 32 - 20, 200 + 2 - H, W, H, i * W, 0, W, H);
    }
    return sheet.toDataURL("image/webp", 1);
  }),
);
await browser.close();
