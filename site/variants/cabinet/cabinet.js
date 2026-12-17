// Cabinet: a front panel that drives the embedded demo client (../../app/demo.html). Paddle
// switches choose the scene, the Manual toggle hands the client to the visitor, Reset replays
// it. The session lamps show the sample project's agents; the bus lamps are only decoration.

const SCENES = [
  { scene: "hero", label: "Agents", readout: "LEAD DELEGATES A REVIEW" },
  { scene: "board", label: "Board", readout: "CARDS MOVE AS AGENTS REPORT" },
  { scene: "card", label: "Card", readout: "CARD SW-42 OPENED" },
  { scene: "git", label: "Git", readout: "READ · STAGE · COMMIT" },
  { scene: "preview", label: "Sandbox", readout: "LAUNCH PREVIEW: MOUNTS AND NETWORK" },
  { scene: "library", label: "Library", readout: "SAVED PROMPTS AND ERRANDS" },
];
// The sample world's sessions (web/src/demo/world.ts), as lamps.
const SESSIONS = [
  ["lead", "amber", true, "Claude Code, working"],
  ["tests", "amber", true, "pi, working"],
  ["docs", "green", false, "Codex, idle"],
  ["links", "blue", false, "worker of docs, done"],
  ["release", "red", false, "Claude Code, exited"],
  ["watch", "green", true, "shell, running tests"],
  ["zsh", "green", false, "shell"],
  ["home", "", false, "shell, idle"],
];

const still = matchMedia("(prefers-reduced-motion: reduce)").matches;

// ---- Lamps ---------------------------------------------------------------------------------
const sessions = document.getElementById("sessions");
for (const [name, color, busy, what] of SESSIONS) {
  const li = document.createElement("li");
  li.title = `${name}: ${what}`;
  li.innerHTML = `<span class="lamp ${color ? `on ${color}` : ""} ${busy ? "breathe" : ""}" aria-hidden="true"></span><small>${name}</small>`;
  li.setAttribute("aria-label", `${name}: ${what}`);
  sessions.append(li);
}
const bus = document.getElementById("bus");
const busLamps = Array.from({ length: 24 }, (_, i) => {
  const li = document.createElement("li");
  const lamp = document.createElement("span");
  lamp.className = `lamp${[1, 4, 5, 9, 14, 17, 20].includes(i) ? " on" : ""}`;
  li.append(lamp);
  bus.append(li);
  return lamp;
});
// A slow, irregular pattern: a few bits change at a time, like a register settling.
if (!still) {
  setInterval(() => {
    if (document.hidden) return;
    for (let i = 0; i < 3; i++) busLamps[Math.floor(Math.random() * busLamps.length)].classList.toggle("on");
  }, 260);
}

// ---- Click sound -----------------------------------------------------------------------------
// Off until the visitor throws the Click toggle. A short filtered noise burst, made on the spot.
let audio = null;
let clicks = false;
function click(heavy = false) {
  if (!clicks) return;
  audio ??= new AudioContext();
  const length = Math.floor(audio.sampleRate * 0.03);
  const buffer = audio.createBuffer(1, length, audio.sampleRate);
  const data = buffer.getChannelData(0);
  for (let i = 0; i < length; i++) data[i] = (Math.random() * 2 - 1) * (1 - i / length) ** 6;
  const source = audio.createBufferSource();
  source.buffer = buffer;
  const filter = audio.createBiquadFilter();
  filter.type = "bandpass";
  filter.frequency.value = heavy ? 900 : 2400;
  const gain = audio.createGain();
  gain.gain.value = 0.35;
  source.connect(filter).connect(gain).connect(audio.destination);
  source.start();
}

// ---- The screen --------------------------------------------------------------------------------
const WIDE = { w: 1280, h: 740 };
const NARROW = {
  hero: { w: 390, h: 620, query: "sidebar=0" },
  board: { w: 520, h: 640 },
  card: { w: 520, h: 660 },
  git: { w: 600, h: 620 },
  preview: { w: 680, h: 620 },
  library: { w: 430, h: 640 },
};
const APP = "../../app/demo.html";
const screen = document.getElementById("screen");
const cabinet = document.querySelector(".cabinet");
const manual = document.getElementById("manual");
const readout = document.getElementById("readout");
let current = 0;
let iframe = null;

const geometry = () => {
  const narrow = screen.clientWidth < 620;
  return narrow ? { ...NARROW[SCENES[current].scene], narrow } : { ...WIDE, narrow };
};
function fit() {
  if (!iframe) return;
  const { w, h } = geometry();
  screen.style.aspectRatio = `${w} / ${h}`;
  iframe.style.transform = `scale(${screen.clientWidth / w})`;
}

function load() {
  const entry = SCENES[current];
  const { w, h, query } = geometry();
  iframe?.remove();
  iframe = document.createElement("iframe");
  iframe.title = `SlopWorld client, ${entry.label} scene, scripted sample data`;
  iframe.tabIndex = -1;
  iframe.style.width = `${w}px`;
  iframe.style.height = `${h}px`;
  iframe.src = `${APP}?${[`scene=${entry.scene}`, query].filter(Boolean).join("&")}`;
  screen.prepend(iframe);
  fit();
  setManual(false);
}

function setManual(on) {
  manual.setAttribute("aria-checked", String(on));
  cabinet.classList.toggle("manual-on", on);
  document.getElementById("run-lamp").className = `lamp on ${on ? "green" : "amber"}`;
  document.getElementById("run-label").textContent = on ? "Manual" : "Run";
  const entry = SCENES[current];
  readout.textContent = `SCENE ${String(current + 1).padStart(2, "0")} · ${entry.label.toUpperCase()} · ${on ? "MANUAL: YOU HAVE CONTROL" : entry.readout}`;
}

function takeOver() {
  // The replay yields to the visitor (web/src/demo/scenes.ts).
  iframe.contentWindow?.postMessage("slop-demo-drive", location.origin);
  setManual(true);
  iframe.tabIndex = 0;
  iframe.focus();
}

// ---- Switches ----------------------------------------------------------------------------------
const group = document.querySelector(".switches");
const paddles = SCENES.map((entry, index) => {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "paddle";
  button.setAttribute("role", "radio");
  button.setAttribute("aria-label", `${entry.label} scene`);
  button.innerHTML = `<span class="lamp" aria-hidden="true"></span><span class="slot" aria-hidden="true"><span class="lever"></span></span><span class="engrave">${entry.label}</span><span class="no" aria-hidden="true">${String(index + 1).padStart(2, "0")}</span>`;
  button.addEventListener("click", () => select(index));
  group.append(button);
  return button;
});

function select(index, quiet = false) {
  current = index;
  paddles.forEach((button, each) => {
    const on = each === index;
    button.setAttribute("aria-checked", String(on));
    button.tabIndex = on ? 0 : -1;
    button.querySelector(".lamp").className = `lamp${on ? " on amber" : ""}`;
  });
  document.getElementById("full").href = `${APP}?scene=${SCENES[index].scene}`;
  if (!quiet) click();
  load();
}

// Arrow keys move along the bank, as in any radio group.
group.addEventListener("keydown", (event) => {
  const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
  if (!step) return;
  event.preventDefault();
  const next = (current + step + SCENES.length) % SCENES.length;
  select(next);
  paddles[next].focus();
});

manual.addEventListener("click", () => {
  click(true);
  if (manual.getAttribute("aria-checked") === "true") load();
  else takeOver();
});
document.getElementById("take").addEventListener("click", () => {
  click(true);
  takeOver();
});
const reset = document.getElementById("reset");
reset.addEventListener("click", () => {
  click(true);
  load();
});
const audioSwitch = document.getElementById("audio");
audioSwitch.addEventListener("click", () => {
  clicks = audioSwitch.getAttribute("aria-checked") !== "true";
  audioSwitch.setAttribute("aria-checked", String(clicks));
  click();
});

// Out of sight while in manual: back to Run, with a fresh replay.
new IntersectionObserver(([entry]) => {
  if (!entry.isIntersecting && manual.getAttribute("aria-checked") === "true") load();
}).observe(screen);
let wasNarrow = null;
new ResizeObserver(() => {
  const { narrow } = geometry();
  if (wasNarrow !== null && narrow !== wasNarrow) load();
  wasNarrow = narrow;
  fit();
}).observe(screen);

select(0, true);

// ---- Copy --------------------------------------------------------------------------------------
const copy = document.getElementById("copy");
copy.addEventListener("click", async () => {
  const code = document.getElementById("cmd");
  const label = copy.querySelector("span");
  click();
  try {
    await navigator.clipboard.writeText(code.textContent);
    label.textContent = "Copied";
  } catch {
    getSelection().selectAllChildren(code);
    label.textContent = "Selected";
  }
  setTimeout(() => (label.textContent = "Copy"), 1600);
});
