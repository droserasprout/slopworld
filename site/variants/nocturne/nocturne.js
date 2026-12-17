// Nocturne: a star field behind the page, and a chart of constellations that steer the
// embedded demo client. Each constellation is a scene of ../../app/demo.html; its stars are
// the sessions, cards and files of the sample project that scene shows.

// ---- The chart ------------------------------------------------------------------------
// Stars sit in a 200×120 box: [x, y, magnitude, label]. Edges join star indexes.
const FIGURES = [
  {
    scene: "hero", name: "The Lead", what: "An agent delegates its review",
    stars: [[46, 34, 3.2, "lead"], [100, 58, 2.2, "review-1"], [154, 30, 1.8, "SW-42"], [62, 104, 1.6, "watch"], [164, 88, 1.2, "tests"]],
    edges: [[0, 1], [1, 2], [1, 3], [3, 4], [4, 2]],
  },
  {
    scene: "board", name: "The Board", what: "Cards move as agents report",
    stars: [[28, 28, 1.6, "SW-44"], [72, 52, 2.4, "SW-42"], [118, 34, 1.4, "SW-45"], [164, 58, 2.0, "SW-40"], [58, 98, 1.2, "SW-46"], [140, 102, 1.6, "SW-43"]],
    edges: [[0, 1], [1, 2], [2, 3], [1, 4], [3, 5], [4, 5]],
  },
  {
    scene: "card", name: "The Card", what: "One card, its checklist and history",
    stars: [[100, 22, 3.0, "SW-42"], [48, 62, 1.4, "checklist"], [152, 62, 1.4, "comments"], [70, 104, 1.2, "picture"], [132, 104, 1.6, "task"]],
    edges: [[0, 1], [0, 2], [1, 3], [2, 4], [3, 4]],
  },
  {
    scene: "git", name: "The Diff", what: "Read it, stage it, commit",
    stars: [[30, 86, 1.6, "plan.rs"], [76, 46, 2.2, "presets.rs"], [124, 66, 1.4, "tests.rs"], [170, 24, 2.8, "commit"]],
    edges: [[0, 1], [1, 2], [2, 3]],
  },
  {
    scene: "preview", name: "The Fence", what: "The sandbox before launch",
    stars: [[100, 60, 3.0, "lead"], [40, 28, 1.2, "~/.ssh"], [160, 28, 1.4, "~/.config"], [36, 98, 1.4, "network"], [164, 96, 1.2, "~/git"]],
    edges: [[1, 2], [2, 4], [4, 3], [3, 1], [0, 1], [0, 4]],
  },
  {
    scene: "library", name: "The Library", what: "Saved prompts and errands",
    stars: [[34, 40, 1.8, "morning"], [84, 26, 1.4, "explain"], [134, 44, 1.6, "status"], [176, 30, 1.2, "review"], [110, 98, 2.4, "timer"]],
    edges: [[0, 1], [1, 2], [2, 3], [2, 4]],
  },
];

const SVG = "http://www.w3.org/2000/svg";
const chart = document.querySelector(".constellations");

function drawFigure(figure) {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "figure";
  button.setAttribute("role", "tab");
  button.dataset.scene = figure.scene;
  button.setAttribute("aria-label", `${figure.name}: ${figure.what}`);
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", "0 0 200 124");
  svg.setAttribute("aria-hidden", "true");
  for (const [a, b] of figure.edges) {
    const [x1, y1] = figure.stars[a];
    const [x2, y2] = figure.stars[b];
    const line = document.createElementNS(SVG, "line");
    Object.entries({ x1, y1, x2, y2, class: "edge", pathLength: 200 }).forEach(([k, v]) => line.setAttribute(k, v));
    svg.append(line);
  }
  figure.stars.forEach(([x, y, mag, label]) => {
    const halo = document.createElementNS(SVG, "circle");
    Object.entries({ cx: x, cy: y, r: 3 + mag * 3.4, class: "halo" }).forEach(([k, v]) => halo.setAttribute(k, v));
    const star = document.createElementNS(SVG, "circle");
    Object.entries({ cx: x, cy: y, r: 0.9 + mag * 0.9, class: "st" }).forEach(([k, v]) => star.setAttribute(k, v));
    const tag = document.createElementNS(SVG, "text");
    const right = x < 150;
    Object.entries({ x: x + (right ? mag + 6 : -mag - 6), y: y + 3, class: "tag", "text-anchor": right ? "start" : "end" }).forEach(([k, v]) => tag.setAttribute(k, v));
    tag.textContent = label;
    svg.append(halo, star, tag);
  });
  const name = document.createElement("span");
  name.className = "name";
  name.textContent = figure.name;
  const what = document.createElement("span");
  what.className = "what";
  what.textContent = figure.what;
  button.append(svg, name, what);
  button.addEventListener("click", () => {
    observe(figure.scene);
    button.scrollIntoView({ block: "nearest", inline: "nearest", behavior: "smooth" });
  });
  return button;
}
FIGURES.forEach((figure) => chart.append(drawFigure(figure)));

// Arrow keys walk the chart like a tab list.
chart.addEventListener("keydown", (event) => {
  const buttons = [...chart.querySelectorAll(".figure")];
  const at = buttons.indexOf(document.activeElement);
  if (at < 0) return;
  const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
  if (!step) return;
  event.preventDefault();
  const next = buttons[(at + step + buttons.length) % buttons.length];
  next.focus();
  next.click();
});

// ---- The eyepiece: the embedded client --------------------------------------------------
// The client is laid out at a logical size and scaled to fit. On a narrow page each scene
// asks for the smallest size it reads well at, so the client lays itself out for a phone.
const WIDE = { w: 1280, h: 760 };
const NARROW = {
  hero: { w: 390, h: 660, query: "sidebar=0" },
  board: { w: 520, h: 680 },
  card: { w: 520, h: 680 },
  git: { w: 600, h: 640 },
  preview: { w: 680, h: 640 },
  library: { w: 430, h: 680 },
};
const APP = "../../app/demo.html";
const lens = document.getElementById("lens");
const eyepiece = document.querySelector(".eyepiece");
const state = document.getElementById("state");
let scene = "hero";
let iframe = null;
let driven = false;

function geometry() {
  const narrow = lens.clientWidth < 640;
  return narrow ? { ...NARROW[scene], narrow } : { ...WIDE, narrow };
}

function fit() {
  if (!iframe) return;
  const { w, h } = geometry();
  lens.style.aspectRatio = `${w} / ${h}`;
  iframe.style.transform = `scale(${lens.clientWidth / w})`;
}

function mount() {
  const { w, h, query, narrow } = geometry();
  iframe?.remove();
  iframe = document.createElement("iframe");
  iframe.title = `SlopWorld client, ${FIGURES.find((each) => each.scene === scene).name}: scripted sample data`;
  iframe.tabIndex = -1;
  iframe.style.width = `${w}px`;
  iframe.style.height = `${h}px`;
  iframe.src = `${APP}?${[`scene=${scene}`, query].filter(Boolean).join("&")}`;
  lens.dataset.narrow = narrow;
  lens.prepend(iframe);
  fit();
  setDriven(false);
}

function setDriven(on) {
  driven = on;
  eyepiece.classList.toggle("driven", on);
  state.textContent = on ? "You have the controls · Replay hands them back" : "Replaying scripted sample data";
}

function observe(next) {
  scene = next;
  for (const button of chart.querySelectorAll(".figure")) button.setAttribute("aria-selected", String(button.dataset.scene === next));
  const figure = FIGURES.find((each) => each.scene === next);
  document.getElementById("observing").innerHTML = `Observing <b>${figure.name}</b>`;
  document.getElementById("observing-stars").textContent = figure.stars.map((each) => each[3]).join(" · ");
  document.getElementById("full").href = `${APP}?scene=${next}`;
  mount();
}

// A click on the client hands it to the visitor: the replay stops steering (web/src/demo/scenes.ts).
document.getElementById("take").addEventListener("click", () => {
  iframe.contentWindow?.postMessage("slop-demo-drive", location.origin);
  setDriven(true);
  iframe.tabIndex = 0;
  iframe.focus();
});
document.getElementById("replay").addEventListener("click", mount);

// Scrolling the client out of sight gives it back to the replay, fresh.
new IntersectionObserver(([entry]) => {
  if (!entry.isIntersecting && driven) mount();
}).observe(lens);

let lastNarrow = null;
new ResizeObserver(() => {
  const { narrow } = geometry();
  if (lastNarrow !== null && narrow !== lastNarrow) mount();
  lastNarrow = narrow;
  fit();
}).observe(lens);

observe("hero");

// ---- Copy the install line --------------------------------------------------------------
const copy = document.getElementById("copy");
copy.addEventListener("click", async () => {
  const text = document.getElementById("cmd").textContent;
  try {
    await navigator.clipboard.writeText(text);
    copy.textContent = "Copied";
  } catch {
    getSelection().selectAllChildren(document.getElementById("cmd"));
    copy.textContent = "Selected";
  }
  setTimeout(() => (copy.textContent = "Copy"), 1600);
});

// ---- The sky ----------------------------------------------------------------------------
// A seeded field, so the sky is the same on every visit. A few stars twinkle, and now and
// then a meteor crosses; both stay still for visitors who ask for reduced motion.
{
  const canvas = document.getElementById("sky");
  const ctx = canvas.getContext("2d");
  const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
  let seed = 7;
  const rand = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  let stars = [];
  let meteor = null;
  let width = 0;
  let height = 0;

  const build = () => {
    const ratio = Math.min(devicePixelRatio || 1, 2);
    width = innerWidth;
    height = innerHeight;
    canvas.width = width * ratio;
    canvas.height = height * ratio;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    seed = 7;
    const count = Math.round((width * height) / 3600);
    stars = Array.from({ length: count }, () => {
      const y = rand() ** 1.4 * height;
      const tone = rand();
      return {
        x: rand() * width,
        y,
        r: rand() ** 6 * 1.5 + 0.35,
        a: 0.25 + rand() * 0.6,
        color: tone > 0.93 ? "220,196,101" : tone > 0.86 ? "133,175,199" : "239,238,216",
        twinkle: rand() > 0.82 ? 0.6 + rand() * 1.8 : 0,
        phase: rand() * 6.28,
      };
    });
  };

  const draw = (time) => {
    ctx.clearRect(0, 0, width, height);
    // A faint band of the galaxy across the upper sky.
    const band = ctx.createLinearGradient(0, height * 0.05, width, height * 0.5);
    band.addColorStop(0, "rgba(133,175,199,0)");
    band.addColorStop(0.45, "rgba(214,206,178,0.035)");
    band.addColorStop(0.55, "rgba(195,198,90,0.03)");
    band.addColorStop(1, "rgba(133,175,199,0)");
    ctx.fillStyle = band;
    ctx.fillRect(0, 0, width, height);
    const t = time / 1000;
    for (const star of stars) {
      const glow = star.twinkle && !still ? 0.55 + 0.45 * Math.sin(t * star.twinkle + star.phase) : 1;
      ctx.fillStyle = `rgba(${star.color},${star.a * glow})`;
      ctx.beginPath();
      ctx.arc(star.x, star.y, star.r, 0, 6.283);
      ctx.fill();
    }
    if (meteor) {
      const age = (time - meteor.start) / 900;
      if (age > 1) meteor = null;
      else {
        const x = meteor.x + meteor.dx * age;
        const y = meteor.y + meteor.dy * age;
        const trail = ctx.createLinearGradient(x, y, x - meteor.dx * 0.18, y - meteor.dy * 0.18);
        trail.addColorStop(0, `rgba(239,238,216,${0.8 * (1 - age)})`);
        trail.addColorStop(1, "rgba(239,238,216,0)");
        ctx.strokeStyle = trail;
        ctx.lineWidth = 1.2;
        ctx.beginPath();
        ctx.moveTo(x, y);
        ctx.lineTo(x - meteor.dx * 0.18, y - meteor.dy * 0.18);
        ctx.stroke();
      }
    }
  };

  let last = 0;
  const loop = (time) => {
    if (!document.hidden && time - last > 50) {
      last = time;
      if (!meteor && Math.random() < 0.0016) {
        meteor = { start: time, x: Math.random() * width * 0.8 + width * 0.1, y: Math.random() * height * 0.3, dx: 260 + Math.random() * 200, dy: 110 + Math.random() * 80 };
      }
      draw(time);
    }
    requestAnimationFrame(loop);
  };

  build();
  addEventListener("resize", () => {
    build();
    draw(performance.now());
  });
  if (still) draw(0);
  else requestAnimationFrame(loop);
}
