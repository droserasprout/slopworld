const find = selector => document.querySelector(selector);
const screenBox = find("#screen");
const scenes = find("select");
const chapters = [...document.querySelectorAll("h3 button")];
const actions = [...document.querySelectorAll("section div button")];
const expand = find("#expand");
let frame;
let driving = false;

function fit() {
  const width = screenBox.clientWidth;
  const height = screenBox.clientHeight;
  if (!width || !height) return;
  const minimum = width < 660 ? [390, 680, 590, 480, 520, 590][scenes.selectedIndex] : 980;
  const scale = Math.min(1, width / minimum, height / 500);
  frame.style.width = width / scale + "px";
  frame.style.height = height / scale + "px";
  frame.style.transform = "scale(" + scale + ")";
}

function takeOver(hint = "Replay to restart the scene.") {
  driving = true;
  find("#state").textContent = "You’re in control";
  find("#hint").textContent = hint;
}

function show(index) {
  scenes.selectedIndex = (index + scenes.length) % scenes.length;
  const chapter = [0, 1, 2, 2, 2, 0][scenes.selectedIndex];
  chapters.forEach((button, i) => {
    button.setAttribute("aria-expanded", i === chapter);
    document.getElementById(button.getAttribute("aria-controls")).hidden = i !== chapter;
  });
  driving = false;
  find("#state").textContent = "Interactive demo";
  find("#hint").textContent = matchMedia("(pointer: coarse)").matches
    ? "Tap inside to take over." : "Click inside to take over.";
  frame = document.createElement("iframe");
  frame.title = "SlopWorld demo · " + scenes.selectedOptions[0].text;
  const mobile = screenBox.clientWidth < 660 && scenes.value === "hero";
  frame.src = "../../app/demo.html?scene=" + scenes.value + (mobile ? "&sidebar=0" : "");
  frame.onload = () => {
    const client = frame.contentWindow;
    for (const type of ["pointerdown", "keydown"]) {
      client.addEventListener(type, event => {
        if (event.isTrusted && !driving) takeOver();
      }, true);
    }
  };
  fit();
  screenBox.replaceChildren(frame);
}

// The demo arranges its panes asynchronously. Wait for each client control
// and abandon the sequence if another scene or a visitor takes over.
async function tryChapter(index) {
  show(index);
  const target = frame;
  const client = frame.contentWindow;
  document.querySelector("main").scrollIntoView({block:"nearest"});
  async function waitFor(selector, label) {
    for (let i = 0; i < 100 && target === frame && !driving; i++) {
      const element = [...client.document.querySelectorAll(selector)]
        .find(node => !label || node.textContent.trim() === label);
      if (element) return element;
      await new Promise(resolve => setTimeout(resolve, 50));
    }
    if (target === frame && !driving) {
      find("#hint").textContent = "Couldn’t open this step. Try Replay.";
    }
    return null;
  }
  if (index === 0) {
    if (!await waitFor('[aria-label="Close presets.rs"], [title="Show sidebar"]')) return;
    client.document.querySelector('[title="Show sidebar"]')?.click();
    for (const [selector, label] of [['[title="Add"]'], [".menu-label", "Agent"], [".menu-label", "Custom"]]) {
      const item = await waitFor(selector, label);
      if (!item) return;
      item.click();
    }
    if (!await waitFor("button", "Save")) return;
    // Leave room for the editor when the phone sidebar was folded.
    if (target.src.includes("sidebar=0")) client.document.querySelector('[title="Hide sidebar"]')?.click();
  } else if (index === 1) {
    const preview = await waitFor("button, [role=tab]", "Preview");
    if (!preview) return;
    preview.click();
  } else if (!await waitFor('[title="Show diff."]')) return;
  client.postMessage("slop-demo-drive", location.origin);
  takeOver(["Name the agent and choose a project.", "Compare Preview and Sandbox.", "Select a file in the Git sidebar."][index]);
}

chapters.forEach((button, i) => button.onclick = () => show(i));
actions.forEach((button, i) => button.onclick = () => tryChapter(i));
scenes.onchange = () => show(scenes.selectedIndex);
find("#prev").onclick = () => show(scenes.selectedIndex - 1);
find("#next").onclick = () => show(scenes.selectedIndex + 1);
find("#replay").onclick = () => show(scenes.selectedIndex);
expand.onclick = () => {
  const full = document.body.classList.toggle("expanded");
  expand.setAttribute("aria-pressed", full);
  expand.setAttribute("aria-label", full ? "Restore demo" : "Expand demo");
  document.querySelectorAll("header,nav,footer").forEach(el => el.inert = full);
};
show(0);
new ResizeObserver(fit).observe(screenBox);
