// Rack variant: draws the scene bays, scales the real demo client into the display bay,
// and keeps the callouts, bay lamps and caption on the same scene.
const NS = "http://www.w3.org/2000/svg";
const node = (parent, tag, attrs, text) => {
  const element = document.createElementNS(NS, tag);
  for (const [key, value] of Object.entries(attrs))
    element.setAttribute(key, value);
  if (text) element.textContent = text;
  parent.append(element);
  return element;
};

const scenes = [...document.querySelectorAll(".labels [data-scene]")];
const bays = document.getElementById("bays");
scenes.forEach((button, i) => {
  const x = 72 + i * 136;
  const bay = node(bays, "g", {
    class: "bay",
    "data-scene": button.dataset.scene,
  });
  node(bay, "rect", {
    x,
    y: 536,
    width: 128,
    height: 68,
    rx: 2,
    fill: "#16170e",
  });
  node(bay, "rect", { x: x + 6, y: 542, width: 116, height: 26, fill: "url(#perf)", opacity: 0.6 });
  node(bay, "rect", { x: x + 6, y: 542, width: 116, height: 26 });
  node(bay, "path", { d: `M${x + 6} 576h116M${x + 112} 584v12` });
  node(bay, "text", { class: "mark", x: x + 8, y: 596 }, `0${i + 1}`);
  node(bay, "circle", { class: "lamp", cx: x + 40, cy: 591.5, r: 3 });
  node(bay, "text", { class: "tiny", x: x + 48, y: 594.5 }, button.querySelector("span").textContent.split(" ")[0].toUpperCase());
});

const frame = document.querySelector("iframe");
const screenBox = frame.parentElement;
const mode = document.querySelector("#mode");
const hint = document.querySelector("#hint");
const lamp = document.querySelector("#lamp");
const expand = document.querySelector("#expand");
const caption = document.querySelector("#bay");

// Render the client at a desktop-like logical size, then scale it into the bay.
new ResizeObserver(([entry]) => {
  const width = entry.contentRect.width;
  const logical = Math.max(800, Math.min(1152, Math.ceil((width * 1.5) / 16) * 16));
  frame.width = logical;
  frame.height = (logical * 9) / 16;
  frame.style.transform = `scale(${width / logical})`;
}).observe(screenBox);

// The first real pointer or key press inside the client hands control to the visitor.
frame.addEventListener("load", () => {
  const win = frame.contentWindow;
  function takeControl(event) {
    if (!event.isTrusted) return;
    mode.textContent = "You’re in control";
    hint.textContent = "Replay restores the sample workspace";
    lamp.classList.add("manual");
    win.removeEventListener("pointerdown", takeControl, true);
    win.removeEventListener("keydown", takeControl, true);
  }
  win.addEventListener("pointerdown", takeControl, true);
  win.addEventListener("keydown", takeControl, true);
});

function play(scene) {
  const index = scenes.findIndex((button) => button.dataset.scene === scene);
  scenes.forEach((button) => button.setAttribute("aria-pressed", button.dataset.scene === scene));
  bays.querySelectorAll(".bay").forEach((bay) => bay.classList.toggle("active", bay.dataset.scene === scene));
  caption.textContent = `Bay 0${index + 1} of 0${scenes.length}`;
  mode.textContent = "Scripted demo";
  hint.textContent = "Click the screen to take control";
  lamp.classList.remove("manual");
  expand.href = "../../app/demo.html?scene=" + scene;
  frame.contentWindow.location.replace(expand.href);
  document.querySelector(".panel").scrollIntoView({ block: "nearest" });
}

scenes.forEach((button) => button.addEventListener("click", () => play(button.dataset.scene)));
// The bays mirror the callouts for pointer users; the buttons stay the accessible control.
bays.addEventListener("click", (event) => {
  const bay = event.target.closest(".bay");
  if (bay) play(bay.dataset.scene);
});
document.querySelector("#replay").addEventListener("click", () =>
  play(document.querySelector("button[aria-pressed=true]").dataset.scene),
);
bays.querySelector(".bay").classList.add("active");
