// Landing page behaviour: embeds the demo client in scaled frames, and switches the
// pinned client's scene as the steps scroll past. The replays themselves live in the client (web/src/demo).

// ---- Client frames ---------------------------------------------------------------
// Each .frame names a scene and the logical size the client should think it has.
// The iframe is created when the frame nears the viewport and scaled to the frame's
// width. It replays its scene until the visitor clicks it; then it is theirs to use, and
// leaving it (a click elsewhere, the Replay button, scrolling away) starts the replay again. Narrow pages may ask for a smaller logical size (data-mw/-mh/-mquery) so the
// client lays itself out for a small screen instead of being shrunk to a postage stamp.

function geometry(frame) {
  const data = frame.dataset;
  const narrow = Boolean(data.mw) && frame.clientWidth < 560;
  const width = Number(narrow ? data.mw : data.w);
  const height = Number(narrow ? data.mh : data.h);
  return { narrow, width, height };
}

function mountFrame(frame, extra) {
  const data = frame.dataset;
  const { narrow, width, height } = geometry(frame);
  frame.style.aspectRatio = `${width} / ${height}`;

  const query = [`scene=${data.scene}`, data.query, narrow && data.mquery, extra].filter(Boolean);
  const iframe = document.createElement("iframe");
  iframe.title = frame.title;
  iframe.tabIndex = -1;
  iframe.style.width = `${width}px`;
  iframe.style.height = `${height}px`;
  // Scale to the content box: the frame's padding is its decoration (site.css).
  const fit = () => {
    const style = getComputedStyle(frame);
    const inner = frame.clientWidth - Number.parseFloat(style.paddingLeft) - Number.parseFloat(style.paddingRight);
    iframe.style.transform = `scale(${inner / width})`;
  };
  new ResizeObserver(fit).observe(frame);
  fit();
  iframe.addEventListener("load", () => {
    setTimeout(() => frame.classList.add("ready"), 500);
    // A paused scene that is already the one showing starts at once, also after a release.
    if (frame.classList.contains("on")) tell(frame, "slop-demo-show");
  });
  iframe.src = `app/demo.html?${query.join("&")}`;

  const take = document.createElement("button");
  take.className = "take";
  take.type = "button";
  take.innerHTML = "<span>Click to try it</span>";
  take.setAttribute("aria-label", `Try it: ${frame.title}`);
  take.addEventListener("click", () => drive(frame));

  const bar = document.createElement("div");
  bar.className = "bar";
  const replay = document.createElement("button");
  replay.type = "button";
  replay.textContent = "↺ Replay";
  replay.addEventListener("click", () => release(frame));
  const full = document.createElement("a");
  full.href = `app/demo.html?scene=${data.scene}`;
  full.target = "_blank";
  full.rel = "noopener";
  full.textContent = "Full size ↗";
  bar.append(replay, full);
  frame.append(iframe, take, bar);
}

// Messages the client understands are listed in web/src/demo/scenes.ts.
function tell(frame, message) {
  frame.querySelector("iframe")?.contentWindow?.postMessage(message, location.origin);
}

// One frame at a time belongs to the visitor.
let driven = null;
function drive(frame) {
  if (driven) release(driven);
  driven = frame;
  frame.classList.add("driven");
  const iframe = frame.querySelector("iframe");
  // The client stops steering its own panes (web/src/demo/scenes.ts).
  tell(frame, "slop-demo-drive");
  iframe.focus();
}
function release(frame) {
  if (driven === frame) driven = null;
  frame.classList.remove("driven", "ready");
  // A fresh client: whatever the visitor changed is gone, and the replay starts over.
  frame.querySelector("iframe").contentWindow.location.reload();
}
addEventListener("pointerdown", (event) => {
  if (driven && !driven.contains(event.target)) release(driven);
});
const away = new IntersectionObserver((entries) => {
  for (const entry of entries) if (!entry.isIntersecting && entry.target === driven) release(driven);
});

// Reserve the space before the client loads, so nothing jumps.
function reserve(frame) {
  const { width, height } = geometry(frame);
  frame.style.aspectRatio = `${width} / ${height}`;
}

// The first screen's client tours itself as soon as the page is up.
for (const frame of document.querySelectorAll(".first .frame")) {
  reserve(frame);
  mountFrame(frame);
  away.observe(frame);
}
const loader = new IntersectionObserver(
  (entries) => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      loader.unobserve(entry.target);
      mountFrame(entry.target);
      away.observe(entry.target);
    }
  },
  { rootMargin: "700px 0px" },
);

// ---- The walk --------------------------------------------------------------------
// Each step names the scenes it shows (data-show, positions in the pinned box). On a
// wide page the scenes share that box, and the step in the middle of the window decides
// which of them show and run; the rest wait, paused. On a narrow page each scene sits
// under the first step that shows it and runs while it is on screen.

const steps = [...document.querySelectorAll(".step")];
const staged = [...document.querySelectorAll(".screen .frame")];
const scenesOf = (step) => (step ? step.dataset.show.split(" ").map((each) => staged[Number(each)]) : []);
// Each step's tag cloud goes with the client that shows it.
const clouds = steps.map((step) => step.querySelector(".tag-cloud"));
const wide = matchMedia("(min-width: 1001px)");
// The two layouts load their frames differently, so crossing over starts the page again.
wide.addEventListener("change", () => location.reload());

if (wide.matches) {
  const screen = document.querySelector(".screen");
  for (const cloud of clouds) if (cloud) screen.append(cloud);
  let active = -1;
  const show = (index) => {
    if (index === active) return;
    active = index;
    steps.forEach((step, each) => step.classList.toggle("on", each === index));
    clouds.forEach((cloud, each) => cloud?.classList.toggle("on", each === index));
    const now = scenesOf(steps[index]);
    // The next step's scenes load ahead of their turn.
    for (const frame of [...now, ...scenesOf(steps[index + 1])]) {
      if (frame.firstChild) continue;
      mountFrame(frame, "paused=1");
      away.observe(frame);
    }
    for (const frame of staged) {
      const on = now.includes(frame);
      if (on === frame.classList.contains("on")) continue;
      if (!on && frame === driven) release(frame);
      frame.classList.toggle("on", on);
      tell(frame, on ? "slop-demo-show" : "slop-demo-hide");
    }
  };
  let queued = false;
  const walk = document.querySelector(".walk");
  const onScroll = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => {
      queued = false;
      // The first screen has its own client: the walk's load once the walk comes into view.
      if (walk.getBoundingClientRect().top > innerHeight) return;
      const middle = innerHeight / 2;
      let index = 0;
      steps.forEach((step, each) => {
        if (step.getBoundingClientRect().top < middle) index = each;
      });
      show(index);
    });
  };
  addEventListener("scroll", onScroll, { passive: true });
  addEventListener("resize", onScroll);
  onScroll();
} else {
  for (const step of steps) {
    step.classList.add("on");
    for (const frame of scenesOf(step)) if (!frame.closest(".step")) step.append(frame);
  }
  for (const frame of staged) {
    reserve(frame);
    loader.observe(frame);
  }
}

// ---- Copy buttons ----------------------------------------------------------------
for (const box of document.querySelectorAll("[data-copy]")) {
  const button = box.querySelector("button");
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(box.dataset.copy);
      box.classList.add("copied");
      button.textContent = "Copied";
      setTimeout(() => {
        box.classList.remove("copied");
        button.textContent = "Copy";
      }, 1600);
    } catch {
      // Clipboard access denied: select the text so the visitor can copy it by hand.
      const range = document.createRange();
      range.selectNodeContents(box.querySelector("code"));
      const selection = getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
    }
  });
}

// ---- Typeface and frame trial (temporary) -----------------------------------------
// ?font= and ?frame= pick among the options site.css and fonts/options.css define; the menus
// bottom left switch between them in place. Goes once they are chosen.
{
  const trials = {
    font: {
      label: "Typeface",
      fallback: "space",
      options: {
        space: "Space Grotesk + Space Mono",
        exo: "Exo 2 + Share Tech Mono",
        chakra: "Chakra Petch + Share Tech Mono",
        oxanium: "Oxanium + Share Tech Mono",
        verdana: "Verdana (system fonts)",
      },
    },
    frame: { label: "Frame", fallback: "plain", options: { plain: "Plain", bevel: "Bevel", gold: "Old gold", tape: "Caution tape" } },
  };
  const params = new URLSearchParams(location.search);
  const box = document.createElement("div");
  box.className = "try";
  for (const [key, trial] of Object.entries(trials)) {
    const current = Object.hasOwn(trial.options, params.get(key)) ? params.get(key) : trial.fallback;
    document.documentElement.dataset[key] = current;
    const label = document.createElement("label");
    label.append(trial.label);
    const select = document.createElement("select");
    for (const [value, name] of Object.entries(trial.options)) select.add(new Option(name, value, false, value === current));
    select.addEventListener("change", () => {
      document.documentElement.dataset[key] = select.value;
      params.set(key, select.value);
      history.replaceState(null, "", `?${params}${location.hash}`);
    });
    label.append(select);
    box.append(label);
  }
  document.body.append(box);
}
