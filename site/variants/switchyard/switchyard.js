const demo = document.querySelector(".demo");
const route = document.querySelector(".route");
const stops = [...route.querySelectorAll("button")];
const screenBox = document.querySelector(".screen");
const frame = document.querySelector("iframe");
const expand = document.querySelector("#expand");
const mode = document.querySelector("#mode");
const hint = document.querySelector("#hint");
let scene = "hero";

function fit() {
  const width = screenBox.clientWidth;
  const compact = width < 560;
  const minimum = compact ? {hero: 390, board: 680, preview: 680, git: 600, library: 540}[scene] : 1100;
  const logicalWidth = Math.max(width, minimum);
  const scale = width / logicalWidth;
  if (!demo.classList.contains("expanded")) {
    screenBox.style.height = (compact ? Math.min(510, width * 1.24) : width * .56) + 2 + "px";
  }
  frame.style.width = logicalWidth + "px";
  frame.style.height = Math.ceil(screenBox.clientHeight / scale) + "px";
  frame.style.transform = 'scale(' + scale + ')';
}

function play() {
  fit();
  const fold = screenBox.clientWidth < 560 && scene === "hero";
  const url = "../../app/demo.html?scene=" + scene + (fold ? "&sidebar=0" : "");
  mode.textContent = "Interactive demo";
  hint.textContent = "Click inside to take control";
  frame.contentWindow.location.replace(url);
}

// The demo handles trusted input itself. Only mirror its state in the caption.
frame.addEventListener("load", () => {
  function takeOver(event) {
    if (!event.isTrusted) return;
    mode.textContent = "You’re in control";
    hint.textContent = "Replay resets the workspace";
  }
  frame.contentWindow.addEventListener("pointerdown", takeOver, true);
  frame.contentWindow.addEventListener("keydown", takeOver, true);
  frame.contentWindow.addEventListener("keydown", escapeDemo, true);
});

stops.forEach((stop, index) => stop.addEventListener("click", () => {
  scene = stop.dataset.scene;
  route.style.setProperty("--stop", index);
  stops.forEach(button => button.setAttribute("aria-pressed", button === stop));
  play();
}));

function toggleSize() {
  const large = demo.classList.toggle("expanded");
  expand.title = large ? "Collapse demo" : "Expand demo";
  expand.setAttribute("aria-label", expand.title);
  fit();
}
function escapeDemo(event) {
  if (event.key === "Escape" && demo.classList.contains("expanded")) toggleSize();
}
window.addEventListener("keydown", escapeDemo);
expand.addEventListener("click", toggleSize);
document.querySelector("#replay").addEventListener("click", play);
new ResizeObserver(fit).observe(screenBox);
play();
