// Tape landing: a small mixing desk whose channels are the demo client's scenes.
// Selecting a channel brings its fader up and puts that scene on the monitor (the real
// client, replaying sample data). Clicking into the monitor, or Talkback, hands it over.

const CHANNELS = [
  { scene: "hero", name: "Terminals", note: "Lead agent, worker review, tests below", gain: 0.62, pan: 0.5 },
  { scene: "board", name: "Board", note: "Cards move as agents report", gain: 0.48, pan: 0.32 },
  { scene: "card", name: "Task", note: "Checklist, thread, worktree", gain: 0.55, pan: 0.66 },
  { scene: "git", name: "Changes", note: "Read the diff, stage, commit", gain: 0.7, pan: 0.42 },
  { scene: "preview", name: "Sandbox", note: "Mounts and network before launch", gain: 0.4, pan: 0.58 },
  { scene: "library", name: "Library", note: "Saved prompts and commands", gain: 0.52, pan: 0.5 },
];
// Fader resting positions for channels that are not selected (0 bottom, 1 top).
const REST = [0.38, 0.3, 0.44, 0.26, 0.34, 0.4];
const UNITY = 0.8;
const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;

const $ = (selector) => document.querySelector(selector);
const strips = $("#strips");
const glass = $("#glass");
const frame = $("#client");
let current = -1;
let driving = false;

// ---- Channel strips ------------------------------------------------------------
function pot(value, label) {
  const angle = -135 + value * 270;
  return `<span class="pot" title="${label}"><svg viewBox="0 0 30 30" aria-hidden="true">
    <circle cx="15" cy="15" r="11"/><line x1="15" y1="15" x2="15" y2="6" transform="rotate(${angle} 15 15)"/></svg>
    <small>${label}</small></span>`;
}
CHANNELS.forEach((channel, i) => {
  const strip = document.createElement("div");
  strip.className = "strip";
  strip.dataset.i = i;
  strip.innerHTML = `
    <span class="num">${String(i + 1).padStart(2, "0")}</span>
    <div class="pots">${pot(channel.gain, "Gain")}${pot(channel.pan, "Pan")}</div>
    <div class="ladder" aria-hidden="true">${"<i></i>".repeat(12)}</div>
    <button type="button" class="sel" role="radio" aria-checked="false" aria-label="Channel ${i + 1}: ${channel.name}. ${channel.note}">Sel</button>
    <div class="fader" aria-hidden="true"><span class="slot"></span><span class="cap"></span></div>
    <span class="tapeLabel">${channel.name}</span>
    <span class="tip">${channel.note}</span>`;
  strip.style.setProperty("--pos", REST[i]);
  strip.addEventListener("click", () => {
    select(i);
    // On a phone the desk sits below the monitor: bring the monitor back into view.
    if (narrow()) glass.scrollIntoView({ block: "center", behavior: reduced ? "auto" : "smooth" });
  });
  strips.append(strip);
});
strips.addEventListener("keydown", (event) => {
  const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
  if (!step) return;
  event.preventDefault();
  select((current + step + CHANNELS.length) % CHANNELS.length);
  strips.children[current].querySelector(".sel").focus();
});

function select(index) {
  if (index === current) return;
  current = index;
  [...strips.children].forEach((strip, i) => {
    const on = i === index;
    strip.classList.toggle("on", on);
    strip.style.setProperty("--pos", on ? UNITY : REST[i]);
    const button = strip.querySelector(".sel");
    button.setAttribute("aria-checked", on);
    button.tabIndex = on ? 0 : -1;
  });
  const channel = CHANNELS[index];
  $("#now").textContent = `Ch ${index + 1} · ${channel.name}`;
  $("#full").href = new URL(`../../app/demo.html?scene=${channel.scene}`, location.href).href;
  history.replaceState(null, "", "#" + channel.scene);
  if (reduced) stillMeters();
  load();
}
// With reduced motion the meters stand still: the selected channel at a steady level.
function stillMeters() {
  [...strips.children].forEach((strip, i) => {
    strip.querySelectorAll(".ladder i").forEach((cell, n) => cell.classList.toggle("lit", i === current && n > 4));
  });
}

// ---- Monitor (the client frame) ------------------------------------------------
const narrow = () => glass.clientWidth < 640;
function fit() {
  const width = glass.clientWidth;
  const logical = narrow() ? Math.max(360, width / 0.92) : Math.max(1200, width);
  const ratio = width / logical;
  frame.style.width = `${logical}px`;
  frame.style.height = `${glass.clientHeight / ratio}px`;
  frame.style.transform = `scale(${ratio})`;
}
function load() {
  const { scene } = CHANNELS[current];
  const url = new URL("../../app/demo.html", location.href);
  url.searchParams.set("scene", scene);
  if (narrow() && scene !== "library") url.searchParams.set("sidebar", "0");
  setDriving(false);
  startedAt = performance.now();
  glass.classList.add("cue");
  frame.contentWindow.location.replace(url.href);
}
frame.addEventListener("load", () => {
  glass.classList.remove("cue");
  // The client gives itself to the visitor at their first click or key (web/src/demo/scenes.ts).
  for (const type of ["pointerdown", "keydown"]) {
    frame.contentWindow.addEventListener(type, (event) => event.isTrusted && setDriving(true), { capture: true });
  }
});
function setDriving(on) {
  driving = on;
  document.body.classList.toggle("live", on);
  $("#talk").hidden = on;
}
function talkback() {
  // Tell the replay to stop steering, then pass the keyboard to the client.
  frame.contentWindow.postMessage("slop-demo-drive", location.origin);
  setDriving(true);
  frame.focus();
  glass.scrollIntoView({ block: "nearest", behavior: reduced ? "auto" : "smooth" });
}
$("#talk").onclick = talkback;
$("#talkback").onclick = talkback;
$("#rewind").onclick = load;
$("#rewind2").onclick = load;

// ---- Tape counter -----------------------------------------------------------------
// Counts on-screen playback time; it keeps running while the visitor drives.
let startedAt = performance.now();
let hiddenAt = 0;
document.addEventListener("visibilitychange", () => {
  if (document.hidden) hiddenAt = performance.now();
  else if (hiddenAt) startedAt += performance.now() - hiddenAt;
});
const counter = $("#counter");
function tick() {
  const ms = performance.now() - startedAt;
  const s = Math.floor(ms / 1000);
  const frames = Math.floor((ms % 1000) / 40);
  counter.textContent = [Math.floor(s / 60), s % 60, frames].map((n) => String(n).padStart(2, "0")).join(":");
}

// ---- Meters ------------------------------------------------------------------------
// The selected channel plays; the rest idle with a little crosstalk. When the visitor
// drives, levels follow their own clicks and keys instead of the replay.
const levels = CHANNELS.map(() => 0);
let pulse = 0;
addEventListener("pointerdown", () => (pulse = 1));
function meters(now) {
  levels.forEach((level, i) => {
    let target;
    if (i === current) {
      const phrase = 0.5 + 0.5 * Math.sin(now / 900 + i) * Math.sin(now / 370);
      target = driving ? 0.25 + pulse * 0.7 : 0.45 + phrase * 0.45 + Math.random() * 0.12;
    } else target = 0.06 + Math.random() * 0.12;
    levels[i] = target > level ? level + (target - level) * 0.6 : level * 0.9 + target * 0.1;
    const lit = Math.round(levels[i] * 12);
    const cells = strips.children[i].querySelectorAll(".ladder i");
    cells.forEach((cell, n) => cell.classList.toggle("lit", 11 - n < lit));
  });
  pulse *= 0.88;
  const master = Math.max(...levels);
  $("#mL").style.setProperty("--l", master);
  $("#mR").style.setProperty("--l", Math.max(0, master - 0.04 + Math.random() * 0.06));
}
let last = 0;
function frameLoop(now) {
  if (now - last > 66) {
    last = now;
    tick();
    if (!reduced) meters(now);
  }
  requestAnimationFrame(frameLoop);
}
requestAnimationFrame(frameLoop);

// ---- Start ----------------------------------------------------------------------------
new ResizeObserver(fit).observe(glass);
fit();
const fromHash = CHANNELS.findIndex((channel) => "#" + channel.scene === location.hash);
select(Math.max(0, fromHash));
