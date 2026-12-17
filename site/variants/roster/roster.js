// Roster landing: each demo scene is presented as a session in a roster.
// Sessions marked "attn" are waiting for the visitor; opening one long enough
// marks it seen, so the waiting count reads like a real inbox.
const sessions = [
  {
    scene: "hero", name: "lead", cli: "claude", state: "attn", task: "Delegated a review, waiting",
    title: "Run agents side by side", hint: "Watch the lead hand a review to a worker. Click inside to take over.",
    colors: ["#c3c65a", "#e4b363", "#16170e"],
    sprite: [
      "..b..b..",
      ".bbbbbb.",
      "aaaaaaaa",
      "aeeaaeea",
      "aeeaaeea",
      "aaaaaaaa",
      ".aaccaa.",
      "..a..a..",
    ],
  },
  {
    scene: "board", name: "planner", cli: "codex", state: "work", task: "Moving cards on the board",
    title: "Track work across agents", hint: "Follow cards as agents move them through the project board.",
    colors: ["#85afc7", "#f0e8c8", "#16170e"],
    sprite: [
      "...bb...",
      "...a....",
      ".aaaaaa.",
      "aaaaaaaa",
      "acaaaaca",
      "aaaaaaaa",
      "abbbbbba",
      ".a....a.",
    ],
  },
  {
    scene: "card", name: "worker-2", cli: "claude", state: "attn", task: "Handoff ready to read",
    title: "Read the handoff", hint: "Open a card to see the checklist and conversation behind a task.",
    colors: ["#d9a07a", "#9fc29a", "#16170e"],
    sprite: [
      "bbbbbbbb",
      ".bbbbbb.",
      ".aaaaaa.",
      "aaccacca",
      "aaaaaaaa",
      ".aaaaaa.",
      "..abba..",
      ".aa..aa.",
    ],
  },
  {
    scene: "git", name: "reviewer", cli: "pi", state: "attn", task: "Patch ready to review",
    title: "Review changes", hint: "Select a file to inspect its diff, then stage and commit.",
    colors: ["#a9b7e0", "#c3c65a", "#16170e"],
    sprite: [
      "a......a",
      ".a....a.",
      ".aaaaaa.",
      "abbabbaa",
      "abcabcaa",
      "aaaaaaaa",
      ".aacaaa.",
      ".a.aa.a.",
    ],
  },
  {
    scene: "preview", name: "scout", cli: "codex", state: "idle", task: "Ready to start in a sandbox",
    title: "Set boundaries for each agent", hint: "Check mounts, network access and resource limits before launch.",
    colors: ["#9fc29a", "#c9c2a5", "#16170e"],
    sprite: [
      "..bbbb..",
      ".bbbbbb.",
      "bbaaaabb",
      ".acaaca.",
      ".aaaaaa.",
      "..acca..",
      ".aaaaaa.",
      "a.a..a.a",
    ],
  },
  {
    scene: "library", name: "errands", cli: "shell", state: "done", task: "Dependency check at 07:00",
    title: "Reuse your workflows", hint: "Run saved prompts, shell commands and scheduled errands.",
    colors: ["#c9c2a5", "#d98a6c", "#16170e"],
    sprite: [
      "........",
      ".aaaaaa.",
      "abbbbbba",
      "acaaaaca",
      "aaaaaaaa",
      "aacccaaa",
      "aaaaaaaa",
      ".aa..aa.",
    ],
  },
];
const labels = { attn: "Needs you", work: "Working", idle: "Ready", done: "Queued", seen: "Seen" };

const find = selector => document.querySelector(selector);
const screenBox = find("#screen");
const roster = find("#roster");
const expand = find("#expand");
let current = -1;
let frame;
let pending;
let seenTimer;
let drivingClient = false;
let lastFocus;
let tabbing = false;

function paint(canvas, { sprite, colors }) {
  const ctx = canvas.getContext("2d");
  ctx.clearRect(0, 0, 8, 8);
  sprite.forEach((row, y) => [...row].forEach((cell, x) => {
    const color = { a: colors[0], b: colors[1], c: colors[2] }[cell];
    if (!color) return;
    ctx.fillStyle = color;
    ctx.fillRect(x, y, 1, 1);
  }));
}

// Twelve cells of recent activity per session; working sessions keep ticking.
function tape(session) {
  const seed = [...session.name].reduce((sum, ch) => sum * 31 + ch.charCodeAt(0), 7);
  return Array.from({ length: 12 }, (_, i) => {
    const r = (seed >> (i % 16)) & 3;
    if (session.state === "idle") return i > 9 ? 1 : 0;
    if (session.state === "done") return i < 8 ? (r ? 2 : 1) : 0;
    if (session.state === "attn") return i > 8 ? 3 : r ? 2 : 1;
    return r ? 2 : 1;
  });
}
function drawTape(row, session) {
  row.querySelector(".tape").replaceChildren(...session.tape.map(level => {
    const cell = document.createElement("i");
    cell.dataset.level = level;
    return cell;
  }));
}

const buttons = sessions.map((session, index) => {
  session.tape = tape(session);
  const item = document.createElement("li");
  const button = document.createElement("button");
  button.dataset.state = session.state;
  button.setAttribute("aria-keyshortcuts", String(index + 1));
  button.innerHTML = `<canvas width="8" height="8" aria-hidden="true"></canvas>
    <span class="name"><b>${session.name}</b><small>${session.cli}</small></span>
    <kbd>${index + 1}</kbd>
    <span class="task">${session.task}</span>
    <span class="pill">${labels[session.state]}</span>
    <span class="tape" aria-hidden="true"></span>`;
  paint(button.querySelector("canvas"), session);
  drawTape(button, session);
  button.onclick = () => select(index, true);
  item.append(button);
  roster.append(item);
  return button;
});

function waiting() {
  return sessions.map((s, i) => s.state === "attn" ? i : -1).filter(i => i >= 0);
}
function renderCount() {
  const count = waiting().length;
  const box = find("#waiting");
  box.dataset.count = count;
  box.textContent = count ? count + " waiting" : "All caught up";
}

function markSeen(index) {
  const session = sessions[index];
  if (session.state !== "attn") return;
  session.state = "seen";
  const button = buttons[index];
  button.dataset.state = "seen";
  button.querySelector(".pill").textContent = labels.seen;
  session.tape = [...session.tape.slice(1), 2];
  drawTape(button, session);
  renderCount();
}

function select(index, now = false) {
  current = (index + sessions.length) % sessions.length;
  const session = sessions[current];
  buttons.forEach((button, i) => {
    if (i === current) button.setAttribute("aria-current", "true");
    else button.removeAttribute("aria-current");
  });
  // Keep the row visible when a short desktop roster scrolls, without moving the page.
  const nav = roster.closest("nav");
  const row = buttons[current];
  if (row.offsetTop < nav.scrollTop) nav.scrollTop = row.offsetTop;
  else if (row.offsetTop + row.offsetHeight > nav.scrollTop + nav.clientHeight) {
    nav.scrollTop = row.offsetTop + row.offsetHeight - nav.clientHeight;
  }
  paint(find("#whoface"), session);
  find("#whoname").textContent = session.name + " · " + session.cli;
  document.querySelector("main").dataset.state = session.state;
  find("#title").textContent = session.title;
  find("#hint").textContent = session.hint;
  find("#status").textContent = "Interactive demo";
  clearTimeout(pending);
  clearTimeout(seenTimer);
  // Arrow keys can sweep the roster; only load the client once they settle.
  if (now) launch();
  else pending = setTimeout(launch, 200);
}

// Scripted pane changes focus a terminal. Keep the roster available until
// a visitor explicitly enters the frame by pointer or keyboard navigation.
document.addEventListener("focusin", event => {
  if (event.target !== frame) lastFocus = event.target;
});
window.addEventListener("blur", () => {
  if (tabbing) return;
  setTimeout(() => {
    if (drivingClient || document.activeElement !== frame) return;
    frame.blur();
    lastFocus?.focus({ preventScroll: true });
  }, 0);
});

function phone() {
  return screenBox.clientWidth < 660;
}
function fit() {
  const width = screenBox.clientWidth;
  if (!width || !frame) return;
  const minimum = phone() ? [390, 480, 520, 600, 680, 590][current] : 980;
  const scale = Math.min(1, width / minimum, screenBox.clientHeight / 500);
  frame.style.width = width / scale + "px";
  frame.style.height = screenBox.clientHeight / scale + "px";
  frame.style.transform = "scale(" + scale + ")";
}

function launch() {
  const index = current;
  const session = sessions[index];
  drivingClient = false;
  frame = document.createElement("iframe");
  frame.title = "SlopWorld demo · " + session.name + " session";
  frame.src = "../../app/demo.html?scene=" + session.scene + (phone() && session.scene === "hero" ? "&sidebar=0" : "");
  frame.onload = () => {
    seenTimer = setTimeout(() => index === current && markSeen(index), 2400);
    // The client itself yields on trusted input. Observe it without intercepting the click.
    const client = frame.contentWindow;
    function driving(event) {
      if (!event.isTrusted) return;
      drivingClient = true;
      markSeen(index);
      find("#status").textContent = "You’re in control";
      find("#hint").textContent = "Replay resets the session and resumes the walkthrough.";
      client.removeEventListener("pointerdown", driving, true);
      client.removeEventListener("keydown", driving, true);
    }
    client.addEventListener("pointerdown", driving, true);
    client.addEventListener("keydown", driving, true);
  };
  fit();
  screenBox.replaceChildren(frame);
}

function nextWaiting() {
  const open = waiting();
  const after = open.find(i => i > current) ?? open[0];
  select(after ?? current + 1, true);
}

// Working sessions keep producing activity while the page is open.
setInterval(() => {
  if (document.hidden || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  sessions.forEach((session, i) => {
    if (session.state !== "work") return;
    session.tape = [...session.tape.slice(1), 1 + (Math.random() < .6)];
    drawTape(buttons[i], session);
  });
}, 1400);

renderCount();
select(0, true);
new ResizeObserver(fit).observe(screenBox);
find("#nextup").onclick = nextWaiting;
find("#prev").onclick = () => select(current - 1, true);
find("#next").onclick = () => select(current + 1, true);
find("#replay").onclick = () => select(current, true);
expand.onclick = () => {
  const full = document.body.classList.toggle("expanded");
  expand.setAttribute("aria-pressed", full);
  expand.setAttribute("aria-label", full ? "Restore demo" : "Expand demo");
  document.querySelectorAll("header,nav,footer").forEach(el => el.inert = full);
  expand.querySelector("path").setAttribute("d", full
    ? "M3 9h6V3m6 0v6h6m0 6h-6v6m-6 0v-6H3"
    : "M4 10V4h6m4 0h6v6m0 4v6h-6m-4 0H4v-6");
};

document.addEventListener("keydown", event => {
  if (event.key === "Tab") {
    tabbing = true;
    setTimeout(() => tabbing = false, 0);
  }
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
  if (event.target.closest?.("input,textarea,select")) return;
  const step = { ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 }[event.key];
  if (step) {
    event.preventDefault();
    const focused = buttons.indexOf(document.activeElement);
    select((focused >= 0 ? focused : current) + step);
    if (roster.contains(document.activeElement)) buttons[current].focus();
    return;
  }
  if (event.repeat) return;
  if (event.key === "Escape" && document.body.classList.contains("expanded")) expand.click();
  if (/^[1-6]$/.test(event.key)) select(Number(event.key) - 1, true);
  if (event.key.toLowerCase() === "n") nextWaiting();
});
