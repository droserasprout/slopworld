// Queue landing: a split-flap departures board of sample agent jobs. Each job leaves from
// a gate, and the gate is a scene of the demo client below the board. The replays live
// in the client itself (web/src/demo/scenes.ts).

const DEMO = "../../app/demo.html";
// Messages the client understands (web/src/demo/scenes.ts).
const DRIVE = "slop-demo-drive";
const SHOW = "slop-demo-show";
const HIDE = "slop-demo-hide";

// ---- Sample departures -----------------------------------------------------------

const JOBS = [
  { gate: "A1", id: "T-114", scene: "hero", time: "09:41", job: ["FIX PAGER OFFSET", "FIX PAGER"], agent: "CLAUDE",
    title: "The lead fixes a bug", body: "Claude Code in its own tmux session finds an off-by-one in the pager, fixes it and hands the review to a Codex worker." },
  { gate: "B2", id: "T-118", scene: "card", time: "09:44", job: ["REVIEW PAGER FIX", "REVIEW FIX"], agent: "CODEX",
    title: "The handoff card", body: "The task travels with a card: checklist, comments, pictures and history, linked to its worktree and other cards." },
  { gate: "B4", id: "T-121", scene: "board", time: "09:52", job: ["TRIAGE SANDBOX", "TRIAGE"], agent: "CLAUDE",
    title: "The project board", body: "Agents read, comment on and move cards with slopctl. The state of the work is on the board, not in scrollback." },
  { gate: "S1", id: "T-123", scene: "preview", time: "09:58", job: ["SANDBOX PREVIEW", "PREVIEW"], agent: "CODEX",
    title: "Security preview", body: "Before a launch, the agent editor lists what the next start gets: mounts, hidden paths, read-only config, network." },
  { gate: "L1", id: "T-125", scene: "library", time: "10:00", job: ["DEPS CHECK", "DEPS CHECK"], agent: "SHELL",
    title: "Library and timers", body: "Saved prompts and shell errands, run once or on a schedule. An errand can start a temporary agent." },
  { gate: "G1", id: "T-126", scene: "git", time: "10:05", job: ["COMMIT PAGER FIX", "COMMIT"], agent: "YOU",
    title: "You review and commit", body: "The Git tab: what changed, each file's diff, staging and the commit. Nothing lands until you say so." },
];

// Remarks and their colours. Working is boarding; done has departed; waiting is for you.
const REMARKS = {
  BOARDING: "go",
  "GATE OPEN": "open",
  SCREENING: "open",
  SCHEDULED: "dim",
  "ON TIME": "dim",
  DEPARTED: "dim",
  CLEARED: "go",
  "FOR YOU": "wait",
  "LAST CALL": "wait",
};
const START = ["BOARDING", "GATE OPEN", "BOARDING", "SCREENING", "SCHEDULED", "ON TIME"];
// [seconds, job index, remark, announcement]
const SCRIPT = [
  [4, 0, "DEPARTED", "A1 · lead: fix and test in, review handed to review-1."],
  [8, 1, "BOARDING", "B2 · review-1 accepted the task in its own worktree."],
  [12, 3, "CLEARED", "S1 · tests: launch preview cleared, private network, keys hidden."],
  [16, 4, "BOARDING", "L1 · timer started the morning dependency check."],
  [20, 2, "FOR YOU", "B4 · docs asks: close SW-398 as a duplicate of SW-391?"],
  [24, 4, "DEPARTED", "L1 · errand exited 0: three updates available."],
  [28, 1, "DEPARTED", "B2 · review-1 finished: approve, with one nit."],
  [32, 5, "LAST CALL", "G1 · your turn: 2 files, +45 −11, ready to commit."],
];
const LOOP = 44;

// ---- Split flaps -----------------------------------------------------------------
// A flap turns forward through the drum to its new character, a few leaves at a time.

const DRUM = " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789:-";
const calm = matchMedia("(prefers-reduced-motion: reduce)");

function makeFlaps(length) {
  const box = document.createElement("span");
  box.className = "flaps";
  for (let i = 0; i < length; i++) {
    const flap = document.createElement("span");
    flap.className = "flap";
    flap.innerHTML = "<i> </i>";
    box.append(flap);
  }
  return box;
}

function turnTo(flap, target) {
  const face = flap.firstChild;
  const from = face.textContent;
  if (from === target) return;
  let index = DRUM.indexOf(from);
  const goal = DRUM.indexOf(target);
  // Characters off the drum show at once; otherwise at most seven leaves fall.
  let leaves = goal < 0 || index < 0 || calm.matches ? 0 : (goal - index + DRUM.length) % DRUM.length;
  const skip = Math.max(0, leaves - 7);
  index = (index + skip) % DRUM.length;
  leaves -= skip;
  clearTimeout(flap._timer);
  const step = () => {
    if (leaves <= 0) {
      face.textContent = target;
      return;
    }
    index = (index + 1) % DRUM.length;
    leaves -= 1;
    face.textContent = leaves === 0 ? target : DRUM[index];
    flap.classList.remove("turn");
    void flap.offsetWidth;
    flap.classList.add("turn");
    flap._timer = setTimeout(step, 72);
  };
  // A little stagger so a word ripples instead of snapping.
  flap._timer = setTimeout(step, Math.random() * 120);
}

function write(box, text) {
  const flaps = box.children;
  const padded = text.toUpperCase().padEnd(flaps.length).slice(0, flaps.length);
  [...flaps].forEach((flap, i) => turnTo(flap, padded[i]));
}

// ---- The board -------------------------------------------------------------------

const board = document.getElementById("board");
const list = document.getElementById("rows");
const ticker = document.getElementById("ticker");
const clockBox = makeFlaps(5);
document.getElementById("clock").replaceWith(clockBox);
clockBox.id = "clock";

let compact = null;
const widths = () => (compact ? { time: 5, job: 10, gate: 2, rem: 9 } : { time: 5, id: 5, job: 17, agent: 6, gate: 2, rem: 9 });
const remarks = [...START];
let rows = [];

function layout() {
  const now = board.clientWidth < 700;
  if (now !== compact) {
    compact = now;
    renderRows();
  }
  // Size the flaps so every column fits the board's width.
  const columns = Object.values(widths());
  const units = columns.reduce((sum, n) => sum + 1.1 * n - 0.1, 0) + 0.9 * (columns.length - 1);
  const room = list.clientWidth - (compact ? 22 : 36);
  const cell = Math.max(8, Math.min(20, Math.floor((room / units) * 10) / 10));
  board.style.setProperty("--cell", `${cell}px`);
  board.style.setProperty("--grid", columns.map((n) => `calc(var(--cell) * ${(1.1 * n - 0.1).toFixed(2)})`).join(" "));
}

function renderRows() {
  list.replaceChildren();
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-label", "Departures");
  const w = widths();
  rows = JOBS.map((job, index) => {
    const li = document.createElement("li");
    li.setAttribute("role", "option");
    li.tabIndex = -1;
    li.dataset.index = index;
    const cells = {};
    for (const key of Object.keys(w)) {
      const box = makeFlaps(w[key]);
      box.classList.add(`k-${key}`);
      li.append(box);
      cells[key] = box;
    }
    li.setAttribute("aria-label", `${job.time}, ${job.job[0].toLowerCase()}, ${job.agent.toLowerCase()}, gate ${job.gate}`);
    li.addEventListener("click", () => select(index, { from: "board" }));
    list.append(li);
    return { li, cells };
  });
  rows.forEach((row, index) => {
    const job = JOBS[index];
    write(row.cells.time, job.time);
    write(row.cells.job, job.job[compact ? 1 : 0]);
    if (row.cells.agent) write(row.cells.agent, job.agent);
    if (row.cells.id) write(row.cells.id, job.id);
    write(row.cells.gate, job.gate);
    setRemark(index, remarks[index]);
  });
  markSelected();
}

function setRemark(index, remark) {
  remarks[index] = remark;
  const box = rows[index]?.cells.rem;
  if (!box) return;
  box.className = `flaps k-rem rem-${REMARKS[remark]}`;
  write(box, remark);
}

list.addEventListener("keydown", (event) => {
  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
  if (step) {
    event.preventDefault();
    select((selected + step + JOBS.length) % JOBS.length, { focus: true });
  } else if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    select(selected, { from: "board" });
  }
});

new ResizeObserver(layout).observe(board);

// The clock and the script.
const pad = (n) => String(n).padStart(2, "0");
function tickClock() {
  const now = new Date();
  write(clockBox, `${pad(now.getHours())}:${pad(now.getMinutes())}`);
}
tickClock();
setInterval(tickClock, 5000);

const opened = Date.now();
let cursor = 0;
let lap = 0;
setInterval(() => {
  const elapsed = (Date.now() - opened) / 1000;
  const thisLap = Math.floor(elapsed / LOOP);
  if (thisLap !== lap) {
    lap = thisLap;
    cursor = 0;
    START.forEach((remark, index) => setRemark(index, remark));
    ticker.textContent = "A new day at the terminal. All jobs on time.";
  }
  const t = elapsed % LOOP;
  while (cursor < SCRIPT.length && SCRIPT[cursor][0] <= t) {
    const [, index, remark, note] = SCRIPT[cursor];
    setRemark(index, remark);
    ticker.textContent = note;
    cursor += 1;
  }
}, 500);

// ---- The gate: the demo client ---------------------------------------------------

const monitor = document.getElementById("monitor");
const stage = monitor.querySelector(".stage");
const statusLine = document.getElementById("status");
const gatesBar = document.querySelector(".gates");
const frames = new Map();
const KEEP = 3;
const WIDE = [1360, 780, ""];
const NARROW = {
  hero: [420, 680, "sidebar=0"],
  card: [540, 680, "sidebar=0"],
  board: [540, 680, "sidebar=0"],
  preview: [680, 700, ""],
  library: [540, 680, "sidebar=0"],
  git: [600, 640, "sidebar=0"],
};
let current = null;
let narrow = null;
let driving = false;
let selected = 0;

const sizeOf = (scene) => (narrow ? NARROW[scene] : WIDE);
const tell = (iframe, message) => iframe.contentWindow?.postMessage(message, location.origin);
// The client starts listening a moment after load: say SHOW a few times.
function wake(iframe, scene) {
  for (const ms of [0, 400, 1200, 2600]) setTimeout(() => scene === current && tell(iframe, SHOW), ms);
}

function fit() {
  const iframe = frames.get(current);
  if (!iframe) return;
  const [w, h] = sizeOf(current);
  monitor.style.aspectRatio = `${w} / ${h}`;
  iframe.style.transform = `scale(${monitor.clientWidth / w})`;
}

function build(scene) {
  const [w, h, query] = sizeOf(scene);
  const iframe = document.createElement("iframe");
  iframe.title = `SlopWorld client: ${JOBS.find((job) => job.scene === scene).title}`;
  iframe.tabIndex = -1;
  iframe.style.width = `${w}px`;
  iframe.style.height = `${h}px`;
  iframe.addEventListener("load", () => {
    setTimeout(() => iframe.classList.add("ready"), 300);
    if (scene === current) wake(iframe, scene);
  });
  iframe.src = `${DEMO}?${[`scene=${scene}`, "paused=1", query].filter(Boolean).join("&")}`;
  stage.append(iframe);
  frames.set(scene, iframe);
  while (frames.size > KEEP) {
    const [oldest, old] = frames.entries().next().value;
    old.remove();
    frames.delete(oldest);
  }
  return iframe;
}

function setDriving(on) {
  driving = on;
  monitor.classList.toggle("driven", on);
  statusLine.classList.toggle("driving", on);
  statusLine.lastElementChild.textContent = on ? "On board: the client is yours. Replay to hand it back." : "Replaying sample data";
}

function show(scene) {
  const previous = frames.get(current);
  if (previous && scene !== current) {
    previous.classList.remove("on");
    previous.tabIndex = -1;
    tell(previous, HIDE);
    if (driving) {
      previous.classList.remove("ready");
      previous.contentWindow?.location.reload();
    }
  }
  setDriving(false);
  current = scene;
  let iframe = frames.get(scene);
  if (iframe) {
    frames.delete(scene);
    frames.set(scene, iframe);
    wake(iframe, scene);
  } else {
    iframe = build(scene);
  }
  iframe.classList.add("on");
  fit();
}

monitor.querySelector(".take").addEventListener("click", () => {
  const iframe = frames.get(current);
  if (!iframe) return;
  setDriving(true);
  tell(iframe, DRIVE);
  iframe.tabIndex = 0;
  iframe.focus();
});
document.getElementById("replay").addEventListener("click", () => {
  const iframe = frames.get(current);
  if (!iframe) return;
  setDriving(false);
  iframe.tabIndex = -1;
  iframe.classList.remove("ready");
  iframe.contentWindow?.location.reload();
});
new ResizeObserver(() => {
  const now = monitor.clientWidth < 700;
  if (narrow !== null && now !== narrow) {
    // The client lays out differently: start again at the new size.
    for (const iframe of frames.values()) iframe.remove();
    frames.clear();
    narrow = now;
    const scene = current;
    current = null;
    if (scene) show(scene);
    return;
  }
  narrow = now;
  fit();
}).observe(monitor);

// Gate chips under the sign, one per job.
const chips = JOBS.map((job, index) => {
  const button = document.createElement("button");
  button.type = "button";
  button.setAttribute("role", "tab");
  button.innerHTML = `<b>${job.gate}</b>${job.title}`;
  button.addEventListener("click", () => select(index));
  button.addEventListener("keydown", (event) => {
    const step = { ArrowRight: 1, ArrowLeft: -1 }[event.key];
    if (!step) return;
    event.preventDefault();
    select((index + step + JOBS.length) % JOBS.length);
    chips[selected].focus();
  });
  gatesBar.append(button);
  return button;
});

function markSelected() {
  rows.forEach((row, index) => {
    row.li.setAttribute("aria-selected", String(index === selected));
    row.li.tabIndex = index === selected ? 0 : -1;
  });
  chips.forEach((chip, index) => {
    chip.setAttribute("aria-selected", String(index === selected));
    chip.tabIndex = index === selected ? 0 : -1;
  });
}

function select(index, { from = "", focus = false } = {}) {
  selected = index;
  markSelected();
  if (focus) rows[index].li.focus();
  const job = JOBS[index];
  document.getElementById("gate-code").textContent = job.gate;
  document.getElementById("gate-title").textContent = `Gate ${job.gate} · ${job.title}`;
  document.getElementById("gate-body").textContent = job.body;
  document.getElementById("full").href = `${DEMO}?scene=${job.scene}`;
  show(job.scene);
  // Coming from the board, walk the visitor to the gate if it is out of sight.
  if (from === "board") {
    const box = monitor.getBoundingClientRect();
    if (box.top > innerHeight * 0.6 || box.bottom < 0) document.getElementById("gate").scrollIntoView({ block: "start" });
  }
}

layout();
requestAnimationFrame(() => select(0));

// ---- Copy ------------------------------------------------------------------------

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
      // No clipboard access: select the command so it can be copied by hand.
      const range = document.createRange();
      range.selectNodeContents(box.querySelector("code"));
      getSelection().removeAllRanges();
      getSelection().addRange(range);
    }
  });
}
