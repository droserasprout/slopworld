// Aperture: a strip of frames, one per demo scene, and the enlargement that prints the chosen
// one as the live client (../../app/demo.html). The advance buttons and the arrow keys wind
// the film; Rewind starts the scene's replay over; a click on the print hands it to the visitor.

// ---- Frames on the roll -------------------------------------------------------------------
// Each thumbnail is a small drawing of the scene's layout in a 160×100 box.
const r = (x, y, w, h, c = "pane") => `<rect class="${c}" x="${x}" y="${y}" width="${w}" height="${h}" rx="1"/>`;
const lines = (x, y, n, widths, c = "txt", gap = 5) =>
  Array.from({ length: n }, (_, i) => r(x, y + i * gap, widths[i % widths.length], 1.8, c)).join("");
const sidebar = (rows = 9) => r(0, 0, 34, 100, "bar") + lines(4, 8, rows, [22, 16, 26, 12, 20], "txt", 6) + r(4, 7, 26, 3.5, "hot");

const FRAMES = [
  {
    scene: "hero", edge: "LEAD AGENT", label: "Lead and worker",
    subject: "An agent fixes a bug and has a worker review it",
    draw: () => sidebar() + r(37, 3, 120, 54) + lines(41, 9, 8, [80, 60, 96, 44, 70]) + r(41, 31, 40, 1.8, "add") + r(41, 36, 34, 1.8, "del") +
      r(37, 60, 120, 37) + lines(41, 66, 5, [70, 76, 64], "add", 5.5),
  },
  {
    scene: "board", edge: "BOARD", label: "The board",
    subject: "Cards cross the board as agents report",
    draw: () => [0, 1, 2, 3].map((col) => r(6 + col * 38, 6, 34, 88, "bar") + lines(10 + col * 38, 10, 1, [16], "txt") +
      Array.from({ length: 3 - (col % 2) }, (_, i) => r(9 + col * 38, 18 + i * 22, 28, 18, col === 1 && i === 0 ? "hot" : "pane")).join("")).join(""),
  },
  {
    scene: "card", edge: "CARD SW-42", label: "One card",
    subject: "A card opened: checklist, picture, comments, history",
    draw: () => [0, 1, 2, 3].map((col) => r(6 + col * 38, 6, 34, 88, "bar")).join("") + r(26, 10, 108, 82, "pane") +
      lines(32, 16, 1, [60], "hot") + lines(32, 26, 4, [50, 64, 44, 58]) + r(96, 24, 32, 24, "blue") + lines(32, 56, 5, [90, 70, 84], "txt", 6),
  },
  {
    scene: "git", edge: "DIFF", label: "Diff and commit",
    subject: "Read the diff, stage what you accept, commit",
    draw: () => r(0, 0, 40, 100, "bar") + lines(4, 8, 4, [30, 26, 34, 20], "txt", 6) + lines(8, 36, 3, [26, 30, 22], "hot", 6) +
      r(43, 3, 114, 94) + lines(48, 9, 3, [70, 50, 84]) + lines(48, 26, 2, [60, 78], "del", 5) + lines(48, 37, 5, [90, 70, 84, 64, 40], "add", 5) + lines(48, 66, 4, [60, 50, 80, 30]),
  },
  {
    scene: "preview", edge: "SANDBOX", label: "Sandbox preview",
    subject: "What the next launch mounts, hides and connects",
    draw: () => r(0, 0, 160, 100, "bg") + r(18, 8, 124, 84, "pane") + lines(24, 14, 1, [40], "hot") +
      [0, 1, 2, 3].map((i) => r(24 + i * 26, 22, 22, 4, i === 3 ? "hot" : "bar")).join("") +
      [0, 1, 2, 3, 4, 5].map((i) => r(24, 34 + i * 9, 70, 2, "txt") + r(110, 33 + i * 9, 24, 4, ["add", "del", "hot", "del", "add", "blue"][i])).join(""),
  },
  {
    scene: "library", edge: "LIBRARY", label: "Library",
    subject: "Saved prompts and errands, once or on a timer",
    draw: () => r(0, 0, 50, 100, "bar") + Array.from({ length: 7 }, (_, i) => r(4, 6 + i * 12, 42, 9, i === 2 ? "hot" : "pane")).join("") +
      r(53, 3, 104, 94) + lines(58, 10, 1, [60], "hot") + lines(58, 20, 7, [84, 70, 90, 50, 76], "txt", 6) + r(58, 70, 30, 10, "blue"),
  },
];

const LOOP = "M10 50 C8 20 40 4 64 6 C90 9 98 32 95 56 C92 84 60 97 36 94 C12 90 3 70 9 42 C12 28 22 17 31 12";
const strip = document.getElementById("strip");
FRAMES.forEach((frame, index) => {
  const li = document.createElement("li");
  li.className = "frame";
  li.dataset.scene = frame.scene;
  li.innerHTML = `<button type="button" aria-label="Frame ${index + 1}: ${frame.subject}">
      <span class="shot"><svg viewBox="0 0 160 100" preserveAspectRatio="none" aria-hidden="true">${r(0, 0, 160, 100, "bg")}${frame.draw()}</svg></span>
      <span class="num"><span>${index + 1}</span><span>${index + 1}A</span></span>
      <span class="what">${frame.label}</span>
    </button>
    <svg class="loop" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true"><path d="${LOOP}" pathLength="1"/></svg>`;
  li.querySelector("button").addEventListener("click", () => wind(index));
  strip.append(li);
});

// ---- The enlargement ----------------------------------------------------------------------
const WIDE = { w: 1280, h: 760 };
const NARROW = {
  hero: { w: 390, h: 640, query: "sidebar=0" },
  board: { w: 520, h: 640 },
  card: { w: 520, h: 660 },
  git: { w: 600, h: 620 },
  preview: { w: 680, h: 620 },
  library: { w: 430, h: 660 },
};
const APP = "../../app/demo.html";
const print = document.getElementById("print");
const enlargement = document.getElementById("enlargement");
const status = document.getElementById("status");
let current = 0;
let iframe = null;
let driven = false;

const geometry = () => {
  const narrow = print.clientWidth < 620;
  return narrow ? { ...NARROW[FRAMES[current].scene], narrow } : { ...WIDE, narrow };
};
function fit() {
  if (!iframe) return;
  const { w, h } = geometry();
  print.style.aspectRatio = `${w} / ${h}`;
  iframe.style.transform = `scale(${print.clientWidth / w})`;
}

function develop() {
  const frame = FRAMES[current];
  const { w, h, query } = geometry();
  iframe?.remove();
  iframe = document.createElement("iframe");
  iframe.title = `SlopWorld client: ${frame.subject} (scripted sample data)`;
  iframe.tabIndex = -1;
  iframe.style.width = `${w}px`;
  iframe.style.height = `${h}px`;
  iframe.src = `${APP}?${[`scene=${frame.scene}`, query].filter(Boolean).join("&")}`;
  print.prepend(iframe);
  fit();
  setDriven(false);
}

function setDriven(on) {
  driven = on;
  enlargement.classList.toggle("driven", on);
  status.lastChild.textContent = on ? "In your hands · Rewind to replay" : "Developing · scripted replay";
}

const pad = (n) => String(n).padStart(2, "0");
function wind(index) {
  current = (index + FRAMES.length) % FRAMES.length;
  const frame = FRAMES[current];
  for (const li of strip.children) li.setAttribute("aria-current", String(li.dataset.scene === frame.scene));
  document.getElementById("counter").innerHTML = `${pad(current + 1)}<small>/${pad(FRAMES.length)}</small>`;
  document.getElementById("subject").textContent = frame.subject;
  document.getElementById("edge-frame").textContent = `▸ ${current + 1}`;
  document.getElementById("edge-name").textContent = frame.edge;
  document.querySelector(".edge.top span:last-child").textContent = `▸ ${current + 2 > FRAMES.length ? 1 : current + 2}`;
  document.getElementById("edge-count").textContent = `${pad(current + 1)} ${"▸".repeat(current + 1)}${"·".repeat(FRAMES.length - current - 1)} ${pad(FRAMES.length)}`;
  document.getElementById("full").href = `${APP}?scene=${frame.scene}`;
  // On a phone the strip scrolls sideways: bring the frame to its middle, never moving the page.
  const li = strip.children[current];
  if (strip.scrollWidth > strip.clientWidth) strip.scrollTo({ left: li.offsetLeft - (strip.clientWidth - li.offsetWidth) / 2, behavior: "smooth" });
  develop();
}

document.getElementById("prev").addEventListener("click", () => wind(current - 1));
document.getElementById("next").addEventListener("click", () => wind(current + 1));
document.getElementById("rewind").addEventListener("click", develop);
// The replay yields to the visitor (web/src/demo/scenes.ts).
document.getElementById("take").addEventListener("click", () => {
  iframe.contentWindow?.postMessage("slop-demo-drive", location.origin);
  setDriven(true);
  iframe.tabIndex = 0;
  iframe.focus();
});
// Arrow keys wind the film, unless the visitor is working in the client or a field.
addEventListener("keydown", (event) => {
  if (event.target.closest?.("input, textarea, select, iframe") || event.altKey || event.ctrlKey || event.metaKey) return;
  if (event.key === "ArrowRight") wind(current + 1);
  else if (event.key === "ArrowLeft") wind(current - 1);
  else return;
  event.preventDefault();
});
// Scrolled out of sight while driven: the print goes back to its replay, fresh.
new IntersectionObserver(([entry]) => {
  if (!entry.isIntersecting && driven) develop();
}).observe(print);
let wasNarrow = null;
new ResizeObserver(() => {
  const { narrow } = geometry();
  if (wasNarrow !== null && narrow !== wasNarrow) develop();
  wasNarrow = narrow;
  fit();
}).observe(print);

wind(0);

// ---- Copy ---------------------------------------------------------------------------------
const copy = document.getElementById("copy");
copy.addEventListener("click", async () => {
  const code = document.getElementById("cmd");
  try {
    await navigator.clipboard.writeText(code.textContent);
    copy.textContent = "Copied";
  } catch {
    getSelection().selectAllChildren(code);
    copy.textContent = "Selected";
  }
  setTimeout(() => (copy.textContent = "Copy"), 1600);
});
