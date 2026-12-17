// Relay landing: one stage for the demo client, six legs that switch its scene, and a
// scripted split-time log. The replays themselves live in the client (web/src/demo/scenes.ts).

const DEMO = "../../app/demo.html";
// Messages the client understands (web/src/demo/scenes.ts).
const DRIVE = "slop-demo-drive";
const SHOW = "slop-demo-show";
const HIDE = "slop-demo-hide";

const LEGS = {
  hero: {
    title: "The lead fixes a bug",
    body: "Claude Code runs in its own tmux session, sandboxed. It finds an off-by-one in the pager, fixes it, then spawns a Codex worker to review the change.",
    cmd: "slopctl worker spawn review",
  },
  card: {
    title: "A task changes hands",
    body: "The handoff is a card: a checklist, comments, pictures and history, linked to the task, its worktree and other cards. Agents read and move it with slopctl.",
    cmd: "slopctl board card SW-412",
  },
  board: {
    title: "Cards move on the board",
    body: "Each project has a kanban board. The state of the race lives there, so you can read it at a glance instead of scrolling through terminals.",
    cmd: "slopctl board assign SW-412",
  },
  preview: {
    title: "What the sandbox gets",
    body: "Before a launch, the agent editor lists what the next start will see: mounts, hidden paths, read-only config and the network mode.",
    cmd: "network = \"private\"",
  },
  library: {
    title: "Prompts and timers",
    body: "Saved prompts and shell errands, run once or on a schedule. An errand can start a temporary agent that leaves when it is done.",
    cmd: "Morning dependency check · 08:00",
  },
  git: {
    title: "You read the diff, commit",
    body: "The Git tab lists what changed in the checkout. Open a file to see its diff, stage what you accept and commit from the same tab.",
    cmd: "git commit -m \"pager: fix last-page offset\"",
  },
};
const ORDER = Object.keys(LEGS);

// Logical client size per scene. A narrow screen asks the client to lay out for a small
// window instead of being shrunk to a postage stamp.
const WIDE = [1280, 760, ""];
const NARROW = {
  hero: [420, 700, "sidebar=0"],
  card: [540, 680, "sidebar=0"],
  board: [540, 680, "sidebar=0"],
  preview: [680, 680, ""],
  library: [540, 680, "sidebar=0"],
  git: [600, 640, "sidebar=0"],
};

// ---- The stage -------------------------------------------------------------------
// One iframe per visited scene, kept so that coming back is instant. The ones not shown
// are told to pause. A click on the stage hands the client to the visitor.

const screen = document.getElementById("screen");
const stage = screen.querySelector(".stage");
const take = screen.querySelector(".take");
const stateLine = document.getElementById("state");
const frames = new Map();
const KEEP = 3;
let current = null;
let narrow = null;

const isNarrow = () => screen.clientWidth < 640;
const sizeOf = (scene) => (narrow ? NARROW[scene] : WIDE);

function tell(iframe, message) {
  iframe.contentWindow?.postMessage(message, location.origin);
}
// The client starts listening a moment after load: say SHOW a few times.
function wake(iframe) {
  for (const ms of [0, 400, 1200, 2600]) setTimeout(() => iframe === frames.get(current) && tell(iframe, SHOW), ms);
}

function fit() {
  const iframe = frames.get(current);
  if (!iframe) return;
  const [w, h] = sizeOf(current);
  screen.style.aspectRatio = `${w} / ${h}`;
  iframe.style.transform = `scale(${screen.clientWidth / w})`;
}

function build(scene) {
  const [w, h, query] = sizeOf(scene);
  const iframe = document.createElement("iframe");
  iframe.title = `SlopWorld client: ${LEGS[scene].title}`;
  iframe.tabIndex = -1;
  iframe.style.width = `${w}px`;
  iframe.style.height = `${h}px`;
  iframe.addEventListener("load", () => {
    setTimeout(() => iframe.classList.add("ready"), 350);
    if (scene === current) wake(iframe);
  });
  iframe.src = `${DEMO}?${[`scene=${scene}`, "paused=1", query].filter(Boolean).join("&")}`;
  stage.append(iframe);
  frames.set(scene, iframe);
  // Forget the least recent clients beyond KEEP.
  while (frames.size > KEEP) {
    const [oldest, old] = frames.entries().next().value;
    if (oldest === current) break;
    old.remove();
    frames.delete(oldest);
  }
  return iframe;
}

function setDriving(on) {
  screen.classList.toggle("driven", on);
  stateLine.classList.toggle("driving", on);
  stateLine.querySelector("span").textContent = on ? "You have the baton. Restart the leg to hand it back." : "Replaying sample data";
}

function show(scene) {
  const previous = frames.get(current);
  if (previous && scene !== current) {
    previous.classList.remove("on");
    tell(previous, HIDE);
    // A client the visitor drove goes back to its replay when it is shown again.
    if (screen.classList.contains("driven")) previous.contentWindow?.location.reload();
  }
  setDriving(false);
  current = scene;
  let iframe = frames.get(scene);
  if (iframe) {
    // Most recent last, for the eviction order.
    frames.delete(scene);
    frames.set(scene, iframe);
    wake(iframe);
  } else {
    iframe = build(scene);
  }
  iframe.classList.add("on");
  iframe.tabIndex = -1;
  fit();
}

function replay() {
  const iframe = frames.get(current);
  if (!iframe) return;
  setDriving(false);
  iframe.classList.remove("ready");
  iframe.tabIndex = -1;
  iframe.contentWindow?.location.reload();
}

take.addEventListener("click", () => {
  const iframe = frames.get(current);
  if (!iframe) return;
  setDriving(true);
  tell(iframe, DRIVE);
  iframe.tabIndex = 0;
  iframe.focus();
});
document.getElementById("replay").addEventListener("click", replay);

new ResizeObserver(() => {
  const now = isNarrow();
  if (narrow !== null && now !== narrow) {
    // The client lays out differently: start the clients again at the new size.
    for (const iframe of frames.values()) iframe.remove();
    frames.clear();
    narrow = now;
    const scene = current;
    current = null;
    show(scene);
    return;
  }
  narrow = now;
  fit();
}).observe(screen);

// ---- Legs ------------------------------------------------------------------------

const rail = document.querySelector(".baton-rail");
const tabs = [...rail.querySelectorAll("[data-scene]")];
const railBaton = rail.querySelector(".rail-baton");

function moveBaton(tab) {
  const x = tab.offsetLeft + (tab.offsetWidth - railBaton.getBoundingClientRect().width) / 2;
  railBaton.style.transform = `translateX(${Math.max(0, x)}px) rotate(${tab.dataset.tilt ?? -4}deg)`;
}

function select(scene, { focus = false } = {}) {
  const index = ORDER.indexOf(scene);
  tabs.forEach((tab, each) => {
    const on = each === index;
    tab.setAttribute("aria-selected", String(on));
    tab.tabIndex = on ? 0 : -1;
    if (on && focus) tab.focus();
    if (on) moveBaton(tab);
  });
  const leg = LEGS[scene];
  document.getElementById("leg-n").textContent = String(index + 1).padStart(2, "0");
  document.getElementById("leg-title").textContent = leg.title;
  document.getElementById("leg-body").textContent = leg.body;
  document.getElementById("leg-cmd").textContent = leg.cmd;
  document.getElementById("full").href = `${DEMO}?scene=${scene}`;
  show(scene);
}

tabs.forEach((tab, index) => {
  tab.addEventListener("click", () => select(tab.dataset.scene));
  tab.addEventListener("keydown", (event) => {
    const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
    if (!step) return;
    event.preventDefault();
    select(ORDER[(index + step + ORDER.length) % ORDER.length], { focus: true });
  });
});
addEventListener("resize", () => moveBaton(tabs.find((tab) => tab.getAttribute("aria-selected") === "true")));

// Start the client only once the page has painted, so the hero art comes first.
requestAnimationFrame(() => select(new URLSearchParams(location.search).get("scene") in LEGS ? new URLSearchParams(location.search).get("scene") : "hero"));

// ---- Split times -----------------------------------------------------------------
// Sample data: one review handoff as its task log would record it.

const SPLITS = [
  ["00:00.0", "lead", "Reads the bug report on card <code>SW-412</code> and opens <code>src/pager.rs</code>."],
  ["00:38.6", "lead", "Finds it: the last page starts one line late. Fixes the offset, adds a test."],
  ["01:02.1", "lead", "Hands off: <code>slopctl worker spawn review</code> with the diff as the task."],
  ["01:03.4", "daemon", "Worker <code>review-1</code> starts in its own sandbox and worktree."],
  ["01:05.0", "worker", "<code>task accept</code>, then reads the diff."],
  ["02:47.9", "worker", "<code>task progress</code>: test passes; one nit on a variable name."],
  ["03:30.2", "worker", "<code>task finish</code>: approve with one nit. The lead is notified."],
  ["03:52.7", "lead", "Renames the variable. Moves the card to Review."],
  ["05:14.0", "you", "Read the diff in the Git tab. Stage, commit. Card done."],
];

const list = document.getElementById("splits");
let splitTimer = 0;
let splitRun = 0;
function runSplits() {
  const run = ++splitRun;
  clearTimeout(splitTimer);
  list.replaceChildren();
  let index = 0;
  const next = () => {
    if (run !== splitRun || index >= SPLITS.length) return;
    const [time, who, what] = SPLITS[index];
    const item = document.createElement("li");
    if (index === SPLITS.length - 1) item.className = "final";
    item.innerHTML = `<time>${time}</time><span class="who ${who}">${who}</span><span class="what">${what}</span>`;
    list.append(item);
    index += 1;
    splitTimer = setTimeout(next, matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 900);
  };
  next();
}
const splitWatch = new IntersectionObserver((entries) => {
  if (entries.some((entry) => entry.isIntersecting)) {
    splitWatch.disconnect();
    runSplits();
  }
}, { threshold: 0.25 });
splitWatch.observe(list);
document.getElementById("rerun").addEventListener("click", runSplits);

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
      // No clipboard access: select the command so it can be copied by hand.
      const range = document.createRange();
      range.selectNodeContents(box.querySelector("code"));
      getSelection().removeAllRanges();
      getSelection().addRange(range);
    }
  });
}
