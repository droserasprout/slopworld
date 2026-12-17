const scenes = [
  ["hero", "sessions", "Run agents side by side", "Watch the lead delegate a review. Click inside to take over."],
  ["board", "board", "Track work across agents", "Follow cards as agents move them through the project board."],
  ["card", "tasks", "Inspect a handoff", "Open a card to read the conversation behind a task."],
  ["git", "git", "Review changes", "Select a file to inspect its diff before committing."],
  ["preview", "sandbox", "Set boundaries for each agent", "Explore the launch preview, sandbox settings and resource limits."],
  ["library", "library", "Reuse your workflows", "Browse saved prompts, shell commands and scheduled errands."],
];
const find = selector => document.querySelector(selector);
const screenBox = find("#screen");
const palette = find("dialog");
const search = find("input");
const results = find("#results");
const expand = find("#expand");
if (navigator.platform.includes("Mac")) find("#commands kbd").textContent = "⌘ K";
let current = 0;
let frame;
let shortcuts = true;
let drivingClient = false;
let lastFocus;
let tabbing = false;

// Scripted pane changes focus a terminal. Keep the launcher available until
// a visitor explicitly enters the frame by pointer or keyboard navigation.
document.addEventListener("focusin", event => {
  if (event.target !== frame) lastFocus = event.target;
});
document.addEventListener("keydown", event => {
  if (event.key === "Tab") {
    tabbing = true;
    setTimeout(() => tabbing = false, 0);
  }
});
window.addEventListener("blur", () => {
  if (tabbing) return;
  setTimeout(() => {
    if (drivingClient || document.activeElement !== frame) return;
    frame.blur();
    lastFocus?.focus({ preventScroll: true });
  }, 0);
});

function fit() {
  const width = screenBox.clientWidth;
  if (!width) return;
  const minimum = width < 660 ? [390, 480, 520, 600, 680, 590][current] : 980;
  const scale = Math.min(1, width / minimum, screenBox.clientHeight / 500);
  frame.style.width = width / scale + "px";
  frame.style.height = screenBox.clientHeight / scale + "px";
  frame.style.transform = "scale(" + scale + ")";
}

function launch(index) {
  current = (index + scenes.length) % scenes.length;
  const [id, name, title, hint] = scenes[current];
  buttons.forEach((button, i) => {
    if (current === i) button.setAttribute("aria-current", "true");
    else button.removeAttribute("aria-current");
  });
  find("#title").textContent = title;
  find("#hint").textContent = hint;
  find("#status").textContent = "Interactive demo";
  drivingClient = false;
  frame = document.createElement("iframe");
  frame.title = "SlopWorld demo · " + name;
  const phone = screenBox.clientWidth < 660 && id === "hero";
  frame.src = "../../app/demo.html?scene=" + id + (phone ? "&sidebar=0" : "");
  frame.onload = () => {
    // The client itself yields on trusted input. Observe it without intercepting the click.
    const client = frame.contentWindow;
    client.addEventListener("keydown", event => {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") {
        event.preventDefault();
        event.stopPropagation();
        find("#commands").click();
      }
    }, true);
    function driving(event) {
      if (!event.isTrusted) return;
      drivingClient = true;
      find("#status").textContent = "You’re in control";
      find("#hint").textContent = "Replay resets the demo and resumes the walkthrough.";
      client.removeEventListener("pointerdown", driving, true);
      client.removeEventListener("keydown", driving, true);
    }
    client.addEventListener("pointerdown", driving, true);
    client.addEventListener("keydown", driving, true);
  };
  fit();
  screenBox.replaceChildren(frame);
}

const buttons = scenes.map(([, name], index) => {
  const button = document.createElement("button");
  button.innerHTML = "<span>" + name + "</span><kbd>" + (index + 1) + "</kbd>";
  button.setAttribute("aria-keyshortcuts", index + 1);
  button.onclick = () => launch(index);
  find("#scenes").append(button);
  return button;
});
launch(0);
new ResizeObserver(fit).observe(screenBox);
find("#prev").onclick = () => launch(current - 1);
find("#next").onclick = () => launch(current + 1);
find("#replay").onclick = () => launch(current);
expand.onclick = () => {
  const full = document.body.classList.toggle("expanded");
  expand.setAttribute("aria-pressed", full);
  expand.setAttribute("aria-label", full ? "Restore demo" : "Expand demo");
  document.querySelectorAll("header,nav,footer").forEach(el => el.inert = full);
  expand.querySelector("path").setAttribute("d", full
    ? "M3 9h6V3m6 0v6h6m0 6h-6v6m-6 0v-6H3"
    : "M4 10V4h6m4 0h6v6m0 4v6h-6m-4 0H4v-6");
};

function renderCommands() {
  const commands = [
    ...scenes.map(([, name, title], i) => [name + " · " + title, () => launch(i)]),
    ["Replay scene", () => launch(current)],
    [expand.ariaLabel, () => expand.click()],
    ["Install on Linux", () => find("#install").click()],
    ["Read documentation", () => find("#docs").click()],
    [(shortcuts ? "Disable" : "Enable") + " number shortcuts", () => {
      shortcuts = !shortcuts;
      buttons.forEach((button, i) => {
        button.querySelector("kbd").hidden = !shortcuts;
        if (shortcuts) button.setAttribute("aria-keyshortcuts", i + 1);
        else button.removeAttribute("aria-keyshortcuts");
      });
    }],
  ];
  results.replaceChildren();
  for (const [label, run] of commands) {
    if (!label.toLowerCase().includes(search.value.trim().toLowerCase())) continue;
    const button = document.createElement("button");
    button.textContent = label;
    button.onclick = () => {
      palette.close();
      run();
    };
    results.append(button);
  }
  if (!results.childElementCount) results.textContent = "No matching commands";
}

find("#commands").onclick = () => {
  search.value = "";
  renderCommands();
  palette.showModal();
  search.focus();
};
search.oninput = renderCommands;
palette.onkeydown = event => {
  if (event.key === "Enter" && event.target === search) {
    event.preventDefault();
    results.firstElementChild?.click();
  }
  if (!["ArrowDown", "ArrowUp"].includes(event.key)) return;
  event.preventDefault();
  const items = [search, ...results.children];
  const step = event.key === "ArrowDown" ? 1 : -1;
  items[(items.indexOf(event.target) + step + items.length) % items.length].focus();
};
document.addEventListener("keydown", event => {
  if (event.defaultPrevented || event.altKey || event.repeat) return;
  if (event.ctrlKey || event.metaKey) {
    if (event.key.toLowerCase() === "k") {
      event.preventDefault();
      if (palette.open) palette.close();
      else find("#commands").click();
    }
    return;
  }
  if (palette.open) return;
  if (event.key === "Escape" && document.body.classList.contains("expanded")) expand.click();
  if (shortcuts && /^[1-6]$/.test(event.key)) launch(Number(event.key) - 1);
});
