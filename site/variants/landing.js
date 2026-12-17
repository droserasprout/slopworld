const docs = "https://slopworld.space/docs/";
const install = docs + "installation/linux.html";
const repo = "https://github.com/droserasprout/slopworld";
const brand =
  '<strong><img src="../logo.webp" width="36" height="36" alt="">SlopWorld</strong>';
const header = `<header>${brand}<a href="${docs}">Docs</a><a href="${repo}">GitHub ↗</a><a class="install" href="${install}">Install</a></header>`;
const footer = `<footer>SlopWorld · Self-hosted on Linux<a href="${install}">Installation guide ↗</a></footer>`;
const start = `<a class="action" href="${install}">Set up SlopWorld →</a>`;
const scenes = {
  hero: [
    "Terminals",
    "Watch a lead agent delegate a review while tests run in a second pane.",
  ],
  board: [
    "Board",
    "Follow the work across the board as agents update their cards.",
  ],
  card: [
    "Task",
    "Open a card to see its checklist, discussion and linked worktree.",
  ],
  git: ["Changes", "Read the patch and choose which files to stage."],
  preview: [
    "Sandbox",
    "Inspect an agent’s mounts and network access before launch.",
  ],
  library: ["Library", "Run saved commands and prompts from the sidebar."],
};
function choices(keys, detailed = false) {
  return keys
    .map((key, i) => {
      const [label, hint] = scenes[key];
      return `<button data-scene="${key}">${detailed ? `<small>0${i + 1}</small>` : ""}${label}${detailed ? `<span>${hint}</span>` : ""}</button>`;
    })
    .join("");
}
const tabs = `<section class="tabs">${choices(["hero", "board", "git", "preview"])}</section>`;
const demo = `<section class="demo" id="demo">
  <div class="screen"><iframe title="Interactive SlopWorld workspace with scripted sample data"></iframe></div>
  <div class="tools"><span>Sample data · Click inside to take over</span>
  <button id="reset">↻ Replay</button><a id="expand" target="_blank" aria-label="Open full demo in a new tab">Expand ↗</a></div>
</section>`;
function intro(title, text, tag = "") {
  return `<article>${tag ? `<small>${tag}</small>` : ""}<h1>${title}</h1><p>${text}</p></article>`;
}

// A stack of contour lines behind the masthead.
function hills() {
  const lines = Array.from(
    { length: 48 },
    (_, i) =>
      `<path d="M0 ${215 + i} Q200 ${240 - i * 2} 430 ${165 + i * 2} T800 ${125 + i * 3} S1080 ${-95 + i * 6} 1400 ${115 + i * 3}"/>`,
  ).join("");
  return `<svg viewBox="0 0 1400 280" aria-hidden="true"><circle cx="1100" cy="78" r="48" fill="#dcc465"/><g fill="none" stroke="#97993f">${lines}</g></svg>`;
}
const designs = {
  ridge: () => `${header}<div class="panorama">${hills()}
    ${intro("Keep your agents<br>in sight.", "A self-hosted workspace for coding agents, terminals and Git.")}</div>
    ${tabs}${demo}`,
  fieldbook: () => `${header}<div class="split"><aside>
    ${intro("From task<br>to <em>patch.</em>", "Give each agent a Git worktree. Follow the task and review the result in SlopWorld.", "Field guide / Parallel work")}
    ${choices(["card", "hero", "git"], true)}</aside>${demo}</div>`,
  console: () => `${header}<div class="command">
    ${intro("Your agents are still running<span>_</span>", "Close the tab. Reconnect to your Linux host and pick up the same terminal sessions.")}
    ${tabs}</div>${demo}`,
  dispatch: () => `${header}<div class="banner">
    ${intro("Who’s working<br>on what?", "SlopWorld connects each coding agent to its tasks, terminal and changes.")}
    ${start}</div>${demo}<div class="strip">${choices(["board", "card", "git"], true)}</div>`,
  canopy: () => `${header}<div class="split"><aside>
    ${intro("Give each agent<br><em>its own space.</em>", "Run coding agents side by side with separate worktrees. Choose which files and networks each agent can reach.", "Self-hosted on Linux")}
    ${start}</aside><div>${demo}<div class="tabs">${choices(["preview", "hero", "git"])}</div></div></div>`,
  manual: () => `<div class="manualGrid"><aside>${brand}
    ${intro("A working tour", "Explore the tools around a live agent session.")}
    ${choices(["hero", "board", "preview", "git", "library"])}
    <a href="${docs}">Read the docs ↗</a>${start}</aside>
    <div><h2></h2>${demo}</div></div>`,
  atlas: () => `${header}<div class="poster"><h1>SlopWorld</h1>
    <p>An IDE and terminal multiplexer for coding agents.<br>Run it on Linux. Work from your browser.</p></div>
    ${demo}${tabs}`,
  review: () => `${header}<div class="patch">
    ${intro("Review the work<br><em>where it happened.</em>", "Switch from a diff to the agent’s terminal or the original task without leaving your project.")}
    <div class="steps">${choices(["git", "hero", "card"], true)}</div></div>${demo}`,
  trail: () => `${header}<div class="trailhead">${hills()}
    ${intro("A home for long-running sessions.", "Keep your coding agents on a Linux host you manage. Return from any browser to see what changed.")}
    <a href="#demo" class="action">Explore the workspace ↓</a></div>
    <div class="split">${demo}<aside>${choices(["hero", "git", "library"], true)}</aside></div>`,
  bench: () => `${header}
    ${intro("Pick up a tool.", "Try SlopWorld’s agent workspace with a sample project.")}
    <div class="benchGrid">${choices(["library", "hero", "preview", "board", "git", "card"])}${demo}</div>`,
};

const params = new URLSearchParams(location.search);
const independent = [
  "orbit",
  "grove",
  "switchyard",
  "journal",
  "stack",
  "roots",
  "harbor",
  "split",
  "press",
  "vellum",
  "delta",
  "radio",
  "nocturne",
  "relay",
  "almanac",
  "blueprint",
  "tape",
  "loom",
  "type",
  "monolith",
  "raster",
  "nightshift",
  "folio",
  "aperture",
  "scope",
  "ledger",
  "tide",
  "quarry",
  "cabinet",
  "queue",
];
const families = {
  grove: ["lookout", "marsh", "valley", "understory"],
  split: ["handoff", "roster", "prompt", "playbook"],
  blueprint: ["cutaway", "rack", "workstation", "portable"],
  lookout: ["watchtower", "clearing", "basecamp", "lantern"],
  watchtower: ["beacon", "ember", "nightfall", "ranger"],
  lantern: ["signal", "firefly"],
  ranger: ["outpost", "switchback", "ridgeline", "kestrel"],
};
// Compare shows the current shortlist.
const shortlist = ["ridgeline", "switchback", "outpost"];
const parents = Object.keys(families);
const variations = parents.flatMap((name) => families[name]);
independent.push(...variations);
const catalog = [...Object.keys(designs), ...independent];
const group = params.get("group");
const family = parents.includes(group) ? group : null;
const comparing = group === "new" || Boolean(family);
const ids = family
  ? [family, ...families[family]]
  : comparing
    ? shortlist
    : catalog;
function title(name) {
  return name[0].toUpperCase() + name.slice(1);
}
function label(key) {
  const parent = parents.find((name) => families[name].includes(key));
  if (parent) return title(key) + " · " + title(parent);
  if (parents.includes(key)) return title(key) + " · Original";
  return title(key);
}
const id = ids.includes(params.get("design")) ? params.get("design") : ids[0];
const index = ids.indexOf(id);
const picks = new Set(
  (params.get("picks") ?? "").split(",").filter((key) => catalog.includes(key)),
);
const device = document.querySelector("#device");
let mode = params.get("device");
if (!["mobile", "desktop"].includes(mode))
  mode = matchMedia("(max-width: 700px)").matches ? "mobile" : "desktop";

function deviceSwitch(update) {
  function sync() {
    for (const button of device.children)
      button.setAttribute("aria-pressed", button.dataset.device === mode);
    update();
  }
  for (const button of device.children) {
    button.onclick = () => {
      mode = button.dataset.device;
      params.set("device", mode);
      history.replaceState(null, "", "?" + params);
      sync();
    };
  }
  sync();
}

function link(query, filter = comparing ? group : "") {
  return (
    "?" +
    query +
    "&device=" +
    mode +
    (filter ? "&group=" + filter : "") +
    (picks.size ? "&picks=" + [...picks].join(",") : "")
  );
}
const select = document.querySelector("select");
for (const key of ids) {
  select.add(
    new Option(
      `${String(catalog.indexOf(key) + 1).padStart(2, "0")} / ${title(key)}`,
      key,
      false,
      key === id,
    ),
  );
}
select.onchange = () => (location.search = link("design=" + select.value));
if (params.has("solo")) document.querySelector("#review").remove();
document.title = "SlopWorld · " + select.selectedOptions[0].text;
const main = document.querySelector("main");
if (params.has("all")) {
  document.querySelector("#review").remove();
  document.title = "SlopWorld · All concepts";
  main.className = "gallery";
  main.innerHTML = `<header>${brand} <span>${ids.length} concepts</span></header>
    <h1>${family ? title(family) + " variations" : comparing ? "Shortlist" : "Landing pages"}</h1>
    <p>Open a design to try the demo. Star your favorites to save a shortlist in the URL.</p>
    <div class="tabs">
    ${[
      ["", "All designs"],
      ["new", "Compare"],
      ...parents.map((key) => [key, title(key)]),
    ]
      .map(
        ([value, name]) =>
          `<a data-filter="${value}" ${(group || "") === value ? 'aria-current="page"' : ""}>${name}</a>`,
      )
      .join("")}
<button id="shortlist"></button></div>
    <section>${[...select.options]
      .map(
        (option) => `
      <div data-key="${option.value}">
        <a><img width="648" height="432" src="previews/${option.value}.jpg" alt="">${label(option.value)}</a>
        <button aria-label="Shortlist ${option.text}"></button>
      </div>`,
      )
      .join("")}</section>`;
  const opener = document.createElement("div");
  opener.className = "opener";
  opener.append("Open demos in", device);
  main.querySelector(".tabs").after(opener);
  let filtered = false;

  const starred = main.querySelector("#shortlist");
  const cards = main.querySelectorAll("[data-key]");
  function refresh() {
    const count = ids.filter((key) => picks.has(key)).length;
    if (!count) filtered = false;
    for (const tab of main.querySelectorAll("[data-filter]"))
      tab.href = link("all", tab.dataset.filter);

    starred.setAttribute("aria-pressed", filtered);
    starred.textContent = filtered ? "Show all" : "Shortlist (" + count + ")";
    starred.disabled = !count;
    for (const card of cards) {
      const key = card.dataset.key;
      const picked = picks.has(key);
      card.hidden = filtered && !picked;
      card.querySelector("a").href = link("design=" + key);
      const button = card.querySelector("button");
      button.setAttribute("aria-pressed", picked);
      button.textContent = picked ? "★" : "☆";
    }
  }

  starred.onclick = () => {
    filtered = !filtered;
    refresh();
  };
  for (const card of cards) {
    card.querySelector("button").onclick = () => {
      const key = card.dataset.key;
      if (picks.has(key)) picks.delete(key);
      else picks.add(key);
      history.replaceState(null, "", link("all"));
      refresh();
    };
  }
  deviceSwitch(refresh);
} else if (!params.has("solo")) {
  const path = independent.includes(id) ? id + "/" : "?design=" + id + "&solo";
  document.querySelector("#solo").href = path;
  main.className = "standalone";
  const frame = document.createElement("iframe");
  frame.title = "SlopWorld · " + id;
  main.append(frame);

  // Resize the actual page viewport so its media queries and demo stay live.
  function fitPreview() {
    const w = main.clientWidth;
    const h = main.clientHeight;
    const mobile = mode === "mobile";
    const width = mobile ? 390 : Math.max(w, 1280);
    const scale = mobile ? Math.min(1, w / width, h / 844) : w / width;
    if (!scale) return;
    const height = mobile
      ? 844
      : Math.min(Math.round(h / scale), Math.round(width * 0.8));
    frame.style.width = width + "px";
    frame.style.height = height + "px";
    frame.style.transform = "scale(" + scale + ")";
    frame.style.left = (w - width * scale) / 2 + "px";
    frame.style.top = (h - height * scale) / 2 + "px";
  }
  deviceSwitch(() => {
    document.querySelector("#all").href = link("all");
    document.querySelector("#prev").href = link(
      "design=" + ids[(index + ids.length - 1) % ids.length],
    );
    document.querySelector("#next").href = link(
      "design=" + ids[(index + 1) % ids.length],
    );
    fitPreview();
  });
  new ResizeObserver(fitPreview).observe(main);
  frame.src = path;
} else if (independent.includes(id)) {
  location.replace(id + "/");
} else {
  renderDemo();
}

function renderDemo() {
  main.className = id;
  main.innerHTML = designs[id]() + footer;

  const frame = document.querySelector("iframe");
  const viewport = frame.parentElement;
  const buttons = [...document.querySelectorAll("[data-scene]")];
  let active;
  function show(scene) {
    active = scene;
    for (const button of buttons)
      button.setAttribute("aria-pressed", button.dataset.scene === scene);
    const heading = document.querySelector("h2");
    if (heading) heading.textContent = scenes[scene][1];
    const url = "../app/demo.html?scene=" + scene;
    document.querySelector("#expand").href = url;
    frame.contentWindow.location.replace(
      url +
        (viewport.clientWidth < 600 && scene !== "library" ? "&sidebar=0" : ""),
    );
  }
  for (const button of buttons)
    button.onclick = () => {
      show(button.dataset.scene);
      viewport.scrollIntoView({ block: "nearest" });
    };
  document.querySelector("#reset").onclick = () => show(active);

  // Keep the client's split panes usable in the narrower desktop layouts.
  function fit() {
    const width = viewport.clientWidth;
    const scale = width < 600 ? 0.9 : Math.min(1, width / 1000);
    frame.style.width = width / scale + "px";
    frame.style.height = viewport.clientHeight / scale + "px";
    frame.style.transform = "scale(" + scale + ")";
  }
  new ResizeObserver(fit).observe(viewport);
  fit();
  show(id === "bench" ? "board" : buttons[0].dataset.scene);
}
