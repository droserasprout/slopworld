// Ledger landing: a table of sample tasks whose rows pick the scene of the demo client
// beside it. The rows' states advance on a script; the client's replays live in the
// client itself (web/src/demo/scenes.ts).

const DEMO = "../../app/demo.html";
// Messages the client understands (web/src/demo/scenes.ts).
const DRIVE = "slop-demo-drive";
const SHOW = "slop-demo-show";
const HIDE = "slop-demo-hide";

// ---- Sample data -----------------------------------------------------------------
// Each row: when it began (seconds before the page opened), its states over the script's
// clock, and the record shown when it is selected.
const LOOP = 48;
const ROWS = [
  {
    id: "7f3a2c",
    scene: "hero",
    title: "Fix the pager's last-page offset",
    route: "you → lead · claude",
    born: 312,
    states: [[0, "working"], [15, "done", "lead finished: fix and test in, review handed to review-1"]],
    shows: "Claude Code in its own tmux session. It fixes the bug, then spawns a Codex worker to review the change.",
    cmd: "slopctl worker spawn review",
    docs: ["Agent collaboration", "https://slopworld.space/docs/agents/agent-collaboration.html"],
  },
  {
    id: "c41d09",
    scene: "card",
    title: "Review the pager fix (SW-412)",
    route: "lead → review-1 · codex",
    born: 64,
    states: [[0, "queued"], [7, "accepted", "review-1 accepted c41d09"], [10, "working"], [24, "working", "review-1 progress: test passes, one nit on a name"], [33, "done", "review-1 finished: approve with one nit"]],
    shows: "The card behind the task: checklist, comments, pictures and history, linked to its task, worktree and other cards.",
    cmd: "slopctl board card SW-412",
    docs: ["Board", "https://slopworld.space/docs/workspace/board.html"],
  },
  {
    id: "0be7f1",
    scene: "board",
    title: "Triage the sandbox cards",
    route: "you → docs · claude",
    born: 1840,
    states: [[0, "working"], [27, "waiting", "docs asks: close SW-398 as a duplicate of SW-391?"]],
    shows: "The project's kanban board. Agents read, comment on and move cards with slopctl; you see the state of the work at a glance.",
    cmd: "slopctl board assign SW-398",
    docs: ["Board", "https://slopworld.space/docs/workspace/board.html"],
  },
  {
    id: "5d2e88",
    scene: "preview",
    title: "Check what agent tests can reach",
    route: "you → tests · codex",
    born: 95,
    states: [[0, "accepted"], [4, "working"], [19, "done", "tests finished: sandbox preview matches the preset"]],
    shows: "The launch preview in the agent editor: what the next start will mount, hide, keep read-only, and which network it gets.",
    cmd: "network = \"private\"",
    docs: ["Sandboxing", "https://slopworld.space/docs/sandbox/sandboxing.html"],
  },
  {
    id: "a90c13",
    scene: "library",
    title: "Morning dependency check",
    route: "timer → shell · 08:00",
    born: 3,
    states: [[0, "scheduled"], [20, "working", "timer started errand: Morning dependency check"], [29, "done", "errand exited 0: 3 updates available"]],
    shows: "The library: saved prompts and shell errands, run once or on a schedule. An errand can start a temporary agent.",
    cmd: "Library → Morning dependency check → Run",
    docs: ["Library", "https://slopworld.space/docs/workspace/library.html"],
  },
  {
    id: "e2b7d4",
    scene: "git",
    title: "Stage and commit the pager fix",
    route: "lead → you",
    born: 0,
    states: [[0, "queued"], [34, "waiting", "ready for you: 2 files changed, +45 −11"]],
    shows: "The Git tab: what changed in the checkout, a file's diff, staging and the commit, in one place. You decide what lands.",
    cmd: "git commit -m \"pager: fix last-page offset\"",
    docs: ["Review changes", "https://slopworld.space/docs/workspace/review-changes.html"],
  },
];

// ---- The client ------------------------------------------------------------------
// One iframe per visited scene (at most KEEP), the hidden ones paused. The client is
// sized to fill the viewport at a scale near 1, so it reads as the real thing.

const viewport = document.getElementById("viewport");
const stage = viewport.querySelector(".stage");
const takeButton = document.getElementById("take-btn");
const dot = document.getElementById("dot");
const demoMeta = document.getElementById("demo-meta");
const frames = new Map();
const KEEP = 3;
let current = null;
let driving = false;

function geometry() {
  const width = viewport.clientWidth;
  const height = viewport.clientHeight;
  const scale = Math.min(1, Math.max(0.62, width / 1080));
  return { scale, width: Math.round(width / scale), height: Math.round(height / scale), narrow: width < 640 };
}

function tell(iframe, message) {
  iframe.contentWindow?.postMessage(message, location.origin);
}
// The client starts listening a moment after load: say SHOW a few times.
function wake(iframe, scene) {
  for (const ms of [0, 400, 1200, 2600]) setTimeout(() => scene === current && tell(iframe, SHOW), ms);
}

function fit() {
  const { scale, width, height } = geometry();
  for (const iframe of frames.values()) {
    iframe.style.width = `${width}px`;
    iframe.style.height = `${height}px`;
    iframe.style.transform = `scale(${scale})`;
  }
  demoMeta.textContent = `scene=${current} · ${width}×${height} · ${Math.round(scale * 100)}%`;
}

function build(scene) {
  const { narrow } = geometry();
  const iframe = document.createElement("iframe");
  iframe.title = `SlopWorld client: ${ROWS.find((row) => row.scene === scene).title}`;
  iframe.tabIndex = -1;
  iframe.addEventListener("load", () => {
    setTimeout(() => iframe.classList.add("ready"), 300);
    if (scene === current) wake(iframe, scene);
  });
  iframe.src = `${DEMO}?${[`scene=${scene}`, "paused=1", narrow && "sidebar=0"].filter(Boolean).join("&")}`;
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
  viewport.classList.toggle("driven", on);
  dot.classList.toggle("driving", on);
  takeButton.setAttribute("aria-pressed", String(on));
  takeButton.textContent = on ? "driving" : "take over";
}

function show(scene) {
  const previous = frames.get(current);
  if (previous && scene !== current) {
    previous.classList.remove("on");
    previous.tabIndex = -1;
    tell(previous, HIDE);
    // A client the visitor drove goes back to its replay.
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
  document.getElementById("full").href = `${DEMO}?scene=${scene}`;
}

function take() {
  const iframe = frames.get(current);
  if (!iframe || driving) return;
  setDriving(true);
  tell(iframe, DRIVE);
  iframe.tabIndex = 0;
  iframe.focus();
}
function replay() {
  const iframe = frames.get(current);
  if (!iframe) return;
  setDriving(false);
  iframe.tabIndex = -1;
  iframe.classList.remove("ready");
  iframe.contentWindow?.location.reload();
}
viewport.querySelector(".take").addEventListener("click", take);
takeButton.addEventListener("click", () => (driving ? replay() : take()));
document.getElementById("replay").addEventListener("click", replay);
new ResizeObserver(fit).observe(viewport);

// ---- The table -------------------------------------------------------------------

const body = document.querySelector("#tasks tbody");
const record = document.querySelector("#record dl");
const tail = document.getElementById("tail");
const meta = document.getElementById("meta");
let selected = 0;

const rowsEls = ROWS.map((row, index) => {
  const tr = document.createElement("tr");
  tr.tabIndex = index === 0 ? 0 : -1;
  tr.setAttribute("aria-selected", "false");
  tr.innerHTML = `<td>${row.id}</td><td><span class="title">${row.title}</span><span class="route">${row.route}</span></td><td><span class="state"></span></td><td class="num"></td>`;
  tr.addEventListener("click", () => select(index));
  body.append(tr);
  return tr;
});

function select(index, { focus = false } = {}) {
  selected = index;
  rowsEls.forEach((tr, each) => {
    tr.setAttribute("aria-selected", String(each === index));
    tr.tabIndex = each === index ? 0 : -1;
  });
  if (focus) rowsEls[index].focus();
  const row = ROWS[index];
  const fields = [
    ["task", `<span>${row.title}</span>`, "lead"],
    ["route", row.route],
    ["shows", row.shows],
    ["try", `<code>${row.cmd}</code>`],
    ["read", `<a href="${row.docs[1]}">${row.docs[0]} →</a>`],
  ];
  record.innerHTML = fields.map(([key, value, cls]) => `<dt>${key}</dt><dd${cls ? ` class="${cls}"` : ""}>${value}</dd>`).join("");
  if (row.scene !== current) show(row.scene);
}

body.addEventListener("keydown", (event) => {
  const step = { ArrowDown: 1, j: 1, ArrowUp: -1, k: -1 }[event.key];
  if (step) {
    event.preventDefault();
    select((selected + step + ROWS.length) % ROWS.length, { focus: true });
  } else if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    take();
  }
});
addEventListener("keydown", (event) => {
  if (event.key === "r" && !event.metaKey && !event.ctrlKey && !event.altKey && document.activeElement?.tagName !== "IFRAME") replay();
});

// ---- The script clock ------------------------------------------------------------
// Ages tick each second; states follow the script and start over every LOOP seconds.

const started = Date.now();
const age = (seconds) => (seconds < 60 ? `${seconds}s` : seconds < 3600 ? `${Math.floor(seconds / 60)}m` : `${Math.floor(seconds / 3600)}h`);
const clock = (date) => date.toTimeString().slice(0, 8);
const shown = ROWS.map(() => "");
let lastLoop = -1;

function tick() {
  const elapsed = Math.floor((Date.now() - started) / 1000);
  const t = elapsed % LOOP;
  const loop = Math.floor(elapsed / LOOP);
  if (loop !== lastLoop) {
    lastLoop = loop;
    tail.innerHTML = `<b>${clock(new Date())}</b> 6 tasks · watching for changes`;
  }
  let working = 0;
  ROWS.forEach((row, index) => {
    let state = row.states[0][1];
    let note = null;
    for (const [at, next, message] of row.states) {
      if (at > t) break;
      state = next;
      if (at === t && message) note = message;
    }
    if (state === "working") working += 1;
    const tr = rowsEls[index];
    const key = `${state}`;
    if (shown[index] !== key) {
      const el = tr.querySelector(".state");
      el.className = `state ${state}`;
      el.textContent = state === "waiting" && row.route.endsWith("you") ? "for you" : state;
      if (shown[index]) {
        tr.classList.remove("flash");
        void tr.offsetWidth;
        tr.classList.add("flash");
      }
      shown[index] = key;
    }
    if (note) tail.innerHTML = `<b>${clock(new Date())}</b> ${note}`;
    // A row's age counts from when it began; the last one is born on its first state change.
    tr.querySelector(".num").textContent = age(row.born + t);
  });
  meta.textContent = `6 rows · ${working} working`;
}
tick();
setInterval(tick, 1000);

// Start the client once the table has painted.
requestAnimationFrame(() => select(0));

// ---- Copy ------------------------------------------------------------------------

for (const box of document.querySelectorAll("[data-copy]")) {
  const button = box.querySelector("button");
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(box.dataset.copy);
      box.classList.add("copied");
      button.textContent = "copied";
      setTimeout(() => {
        box.classList.remove("copied");
        button.textContent = "copy";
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
