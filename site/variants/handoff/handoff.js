const scenes = [
  ["board", 480, "Board", "Find the bug report", "The docs agent won’t start. Its launch error is attached to SW-42 on the project board."],
  ["card", 520, "Card", "Trace the failure", "The lead reproduces the crash. A sandbox mount points to a symlink whose target is gone."],
  ["preview", 680, "Sandbox", "Inspect the mounts", "Check the lead’s launch preview. The fix should skip the broken mount and report it here."],
  ["hero", 390, "Agents", "Hand off the review", "The lead patches the path check. A second agent reviews the diff and asks for a regression test."],
  ["git", 600, "Git", "Review the patch", "The lead adds the test. Inspect the changes in presets.rs and plan.rs before staging the patch."],
];
const find = selector => document.querySelector(selector);
const screenBox = find("#screen");
const expand = find("#expand");
const statusLine = find("#status");
const compact = matchMedia("(max-width:900px)");
let current = 0;
let frame;
let driving = false;

function fit() {
  const width = screenBox.clientWidth;
  const height = screenBox.clientHeight;
  if (!width || !height) return;
  const minimum = width < 660 ? scenes[current][1] : 980;
  const scale = Math.min(1, width / minimum, height / 500);
  frame.style.width = width / scale + "px";
  frame.style.height = height / scale + "px";
  frame.style.transform = "scale(" + scale + ")";
}

function showStatus() {
  if (compact.matches) {
    statusLine.textContent = driving ? "In control" : "Tap to take over";
  } else {
    statusLine.innerHTML = driving
      ? 'In control<span>Replay resets the demo</span>'
      : 'Live demo<span>Click to take over</span>';
  }
}

function launch(index) {
  current = (index + scenes.length) % scenes.length;
  const [id, , name, title, story] = scenes[current];
  buttons.forEach((button, i) => {
    if (i === current) button.setAttribute("aria-current", "step");
    else button.removeAttribute("aria-current");
  });
  find("strong").textContent = "0" + (current + 1) + " / " + name + " · " + title;
  find(".caption p").textContent = story;
  driving = false;
  showStatus();
  frame = document.createElement("iframe");
  frame.title = "SlopWorld demo · " + name;
  frame.src = "../../app/demo.html?scene=" + id + (id === "hero" && screenBox.clientWidth < 660 ? "&sidebar=0" : "");
  frame.onload = () => {
    const client = frame.contentWindow;
    function takeOver(event) {
      if (!event.isTrusted) return;
      driving = true;
      showStatus();
      client.removeEventListener("pointerdown", takeOver, true);
      client.removeEventListener("keydown", takeOver, true);
    }
    client.addEventListener("pointerdown", takeOver, true);
    client.addEventListener("keydown", takeOver, true);
    client.addEventListener("keydown", event => {
      if (event.key === "Escape" && event.shiftKey) {
        event.preventDefault();
        event.stopPropagation();
        find("#replay").focus();
      }
    }, true);
  };
  fit();
  screenBox.replaceChildren(frame);
}

const buttons = scenes.map(([, , name, title], i) => {
  const button = document.createElement("button");
  button.innerHTML = '<b>' + (i+1) + '</b><span></span><svg viewBox="0 0 24 24" aria-hidden="true"><path d="m9 6 6 6-6 6"/></svg>';
  button.setAttribute("aria-label", (i+1) + ". " + name + " · " + title);
  button.setAttribute("aria-keyshortcuts", i+1);
  button.onclick = () => launch(i);
  find("#steps").append(button);
  return button;
});
function labelSteps() {
  showStatus();
  buttons.forEach((button,i) => button.querySelector("span").textContent = scenes[i][compact.matches ? 2 : 3]);
}
compact.onchange = labelSteps;
labelSteps();
launch(0);
new ResizeObserver(fit).observe(screenBox);
find("#prev").onclick = () => launch(current-1);
find("#next").onclick = () => launch(current+1);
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

// Scripted terminal focus must leave the scene shortcuts available.
let lastFocus;
let tabbing = false;
document.addEventListener("focusin", event => {
  if (event.target !== frame) lastFocus = event.target;
});
window.addEventListener("blur", () => {
  if (tabbing) return;
  setTimeout(() => {
    if (driving || document.activeElement !== frame) return;
    frame.blur();
    lastFocus?.focus({preventScroll:true});
  }, 0);
});
document.addEventListener("keydown", event => {
  if (event.key === "Tab") {
    tabbing = true;
    setTimeout(() => tabbing = false, 0);
  }
  if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.repeat) return;
  if (event.key === "Escape" && document.body.classList.contains("expanded")) expand.click();
  if (/^[1-5]$/.test(event.key)) launch(Number(event.key)-1);
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    if (compact.matches && !event.target.closest("nav")) return;
    event.preventDefault();
    launch(current + (event.key === "ArrowDown" ? 1 : -1));
    buttons[current].focus({preventScroll:true});
  }
});
