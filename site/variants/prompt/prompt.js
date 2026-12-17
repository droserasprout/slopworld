const scenes = [
  ["hero", "sessions", "tmux shell terminal agents", "M3 4h18v16H3zM7 9l3 3-3 3m6 0h4"],
  ["board", "board", "project kanban", "M3 4h18v16H3zM9 4v16m6-16v16M6 8v3m6-3v6m6-6v2"],
  ["card", "tasks", "card handoff", "M4 6h16v11H9l-5 4zM8 10h8m-8 3h5"],
  ["git", "diffs", "git changes review", "M6 8v8m12-8c0 6-12 3-12 8M9 5a3 3 0 1 1-6 0 3 3 0 0 1 6 0M9 19a3 3 0 1 1-6 0 3 3 0 0 1 6 0M21 5a3 3 0 1 1-6 0 3 3 0 0 1 6 0"],
  ["preview", "sandbox", "preview limits launch", "M12 2l9 5v10l-9 5-9-5V7zM3 7l9 5 9-5m-9 5v10"],
  ["library", "library", "commands prompts errands", "M4 4v16m5-16v16m4-15 4-1 4 15-4 1z"],
];
const find = selector => document.querySelector(selector);
const search = find("input");
const screenBox = find("#screen");
const expand = find("#expand");
let current = 0;
let selected = 0;
let frame;
let driving = false;

const buttons = scenes.map(([id, name, , path], index) => {
  const option = document.createElement("button");
  option.innerHTML = '<svg aria-hidden="true" viewBox="0 0 24 24"><path d="' + path + '"/></svg>' + name;
  option.id = id;
  option.tabIndex = -1;
  option.setAttribute("role", "option");
  option.onclick = () => launch(index);
  find("#views").append(option);
  return option;
});

function select(index) {
  selected = index;
  buttons.forEach((button, i) => button.setAttribute("aria-selected", i === index));
  if (index === -1) search.removeAttribute("aria-activedescendant");
  else search.setAttribute("aria-activedescendant", buttons[index].id);
}

function filter() {
  const query = search.value.trim().toLowerCase();
  buttons.forEach((button, i) => {
    button.hidden = !scenes[i].slice(0,3).join(" ").includes(query);
  });
  select(query ? buttons.findIndex(button => !button.hidden) : current);
  find("#empty").hidden = selected !== -1;
}
search.oninput = filter;

document.addEventListener("keydown", event => {
  if (event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return;
  const key = event.key;
  if (document.body.classList.contains("expanded")) {
    if (key === "Escape") expand.click();
    return;
  }
  if (key === "Escape") {
    search.value = "";
    filter();
    search.blur();
  } else if (key === "ArrowDown" || key === "ArrowUp") {
    event.preventDefault();
    if (selected === -1) return;
    search.focus();
    const visible = buttons.filter(button => !button.hidden);
    const next = visible.indexOf(buttons[selected]) + (key === "ArrowDown" ? 1 : -1);
    select(buttons.indexOf(visible[(next + visible.length) % visible.length]));
  } else if (key === "Enter" && event.target === search && selected !== -1) {
    launch(selected);
  } else if (key === "/") {
    event.preventDefault();
    search.select();
  } else if (event.target !== search && /^[a-z0-9]$/i.test(key)) {
    event.preventDefault();
    search.focus();
    search.value += key;
    filter();
  }
});

// Scripted terminal focus must not steal keystrokes from the launcher.
let tabbing = false;
let lastFocus;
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
    if (driving || document.activeElement !== frame) return;
    frame.blur();
    lastFocus?.focus({preventScroll:true});
  }, 0);
});

function fit() {
  const width = screenBox.clientWidth;
  const height = screenBox.clientHeight;
  if (!width || !height) return;
  const minimum = width < 660 ? [390,480,520,600,680,590][current] : 980;
  const scale = Math.min(1, width / minimum, height / 500);
  frame.style.width = width / scale + "px";
  frame.style.height = height / scale + "px";
  frame.style.transform = "scale(" + scale + ")";
}

function launch(index) {
  current = (index + scenes.length) % scenes.length;
  const [id, name] = scenes[current];
  buttons.forEach((button, i) => {
    if (current === i) button.setAttribute("aria-current", "true");
    else button.removeAttribute("aria-current");
  });
  search.value = "";
  filter();
  const phone = matchMedia("(max-width:840px)").matches;
  if (phone && frame) {
    search.blur();
    find("main").scrollIntoView();
  }
  find("#scene").textContent = "0" + (current+1) + " / " + name;
  find("#status").textContent = "Interactive demo";
  find("#hint").textContent = phone ? "Tap to take over" : "Click inside to take over";
  driving = false;
  const client = document.createElement("iframe");
  client.title = "SlopWorld demo · " + name;
  client.src = "../../app/demo.html?scene=" + id + (screenBox.clientWidth < 660 && id === "hero" ? "&sidebar=0" : "");
  client.onload = () => {
    function takeover(event) {
      if (!event.isTrusted || driving || client !== frame) return;
      driving = true;
      find("#status").textContent = "You’re in control";
      find("#hint").textContent = "Replay to reset";
    }
    client.contentWindow.addEventListener("pointerdown", takeover, true);
    client.contentWindow.addEventListener("keydown", takeover, true);
  };
  frame = client;
  fit();
  screenBox.replaceChildren(frame);
}

find("#prev").onclick = () => launch(current - 1);
find("#next").onclick = () => launch(current + 1);
find("#replay").onclick = () => launch(current);
expand.onclick = () => {
  const full = document.body.classList.toggle("expanded");
  find("aside").inert = full;
  expand.setAttribute("aria-pressed", full);
  expand.setAttribute("aria-label", full ? "Restore demo" : "Expand demo");
  expand.querySelector("path").setAttribute("d", full
    ? "M3 9h6V3m6 0v6h6m0 6h-6v6m-6 0v-6H3"
    : "M4 10V4h6m4 0h6v6m0 4v6h-6m-4 0H4v-6");
};
launch(0);
new ResizeObserver(fit).observe(screenBox);
