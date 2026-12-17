const select = (selector) => document.querySelector(selector);

// Repeatable star positions and engraved latitude lines, in chart coordinates.
let seed = 48;
function random() {
  seed = (seed * 16807) % 2147483647;
  return seed / 2147483647;
}
function drawChart() {
  let sky = "";
  for (let i = 0; i < 340; i++) {
    const x = random() * 620,
      y = random() * 410;
    sky += `<circle cx="${x}" cy="${y}" r="${random() + 0.25}" opacity="${random() * 0.7 + 0.15}" fill="currentColor"/>`;
  }
  for (const [x, y] of [
    [50, 140],
    [203, 24],
    [440, 108],
    [545, 324],
    [230, 299],
    [398, 377],
    [600, 173],
    [85, 350],
  ]) {
    sky += `<use href="#star" x="${x}" y="${y}"/>`;
  }
  select("#sky").innerHTML = sky;
  let bands = "";
  for (let y = -88; y < 88; y += 2) {
    const radius = Math.sqrt(Math.max(0, 84 ** 2 - y ** 2));
    let path = "";
    for (let x = -86; x <= 86; x += 2) {
      const depth = Math.sqrt(Math.max(0, radius ** 2 - x ** 2));
      const wave = Math.sin(x / 19 + y / 14 + 1.6 * Math.sin(y / 9)) * 4 + Math.sin(x / 7 + y / 8) * 1.7;
      const height = y + depth * (0.2 + wave / 75) + random() * 0.55;
      path += (path ? "L" : "M") + x + " " + height.toFixed(2);
    }
    bands += `<path d="${path}" fill="none" stroke="${random() < 0.8 ? "#16170e" : "#efeed8"}" opacity=".68" stroke-width="${0.4 + random() * 1.15}"/>`;
  }
  select("#texture").innerHTML = bands;
}
drawChart();

const scenes = [
  ["hero", "Sessions", 310, 284, "M4 5l7 7-7 7m9 0h7"],
  ["board", "Board", 169, 83, "M3 4h18v16H3zM9 4v16M15 4v16"],
  ["card", "Task card", 417, 50, "M5 3h14v18H5zM9 8h6m-6 5 2 2 4-4"],
  [
    "git",
    "Git diff",
    509,
    182,
    "M6 3v12m3 3a3 3 0 1 1-6 0 3 3 0 0 1 6 0Zm12-12a3 3 0 1 1-6 0 3 3 0 0 1 6 0ZM18 9q0 9-9 9",
  ],
  ["preview", "Sandbox", 457, 331, "M3 7l9-5 9 5v10l-9 5-9-5zM3 7l9 5 9-5m-9 5v10"],
  ["library", "Library", 92, 256, "M4 4v16m5-16v16m5-15 5 15"],
];
const frame = select("iframe");
const demo = select("#demo");
let active = 0;
const nodes = scenes.map(([id, label, x, y, icon], index) => {
  const node = document.createElement("button");
  node.className = id === "hero" ? "node host" : "node";
  node.style.left = (x / 620) * 100 + "%";
  node.style.top = (y / 410) * 100 + "%";
  node.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${icon}"/></svg>${label}`;
  node.onclick = () => {
    show(index);
    if (demo.getBoundingClientRect().top > innerHeight * 0.6) demo.scrollIntoView();
  };
  select(".map").append(node);
  return node;
});

function takeOver(event) {
  if (!event.isTrusted) return;
  select(".status").textContent = "Exploring";
  select(".hint").textContent = "Replay to restart the scene";
}
function toggleSize() {
  if (!demo.classList.contains("expanded")) demo.parentElement.style.paddingBottom = demo.offsetHeight + "px";
  const expanded = demo.classList.toggle("expanded");
  if (!expanded) demo.parentElement.style.paddingBottom = "";
  for (const area of document.querySelectorAll("header, .intro, footer")) area.inert = expanded;
  select("#size").setAttribute("aria-label", expanded ? "Restore demo" : "Expand demo");
  select("#size use").setAttribute("href", expanded ? "#shrink" : "#expand");
}
function escape(event) {
  if (event.key === "Escape" && demo.classList.contains("expanded")) toggleSize();
}
document.addEventListener("keydown", escape);
frame.onload = () => {
  const client = frame.contentWindow;
  client.addEventListener("pointerdown", takeOver, true);
  client.addEventListener("keydown", takeOver, true);
  client.addEventListener("keydown", escape, true);
};
function show(index) {
  active = (index + scenes.length) % scenes.length;
  const [id, label] = scenes[active];
  nodes.forEach((node, i) => node.setAttribute("aria-pressed", i === active));
  select(".bar strong").textContent = label;
  select(".status").textContent = "Live demo";
  select(".hint").textContent = "Click inside to take over";
  const fold = innerWidth < 700 && !["library", "git"].includes(id);
  frame.contentWindow.location.replace("../../app/demo.html?scene=" + id + (fold ? "&sidebar=0" : ""));
}
select("#size").onclick = toggleSize;
select("#prev").onclick = () => show(active - 1);
select("#next").onclick = () => show(active + 1);
select("#replay").onclick = () => show(active);
show(0);
