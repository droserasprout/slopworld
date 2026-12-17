const demo = document.querySelector(".demo");
const viewport = document.querySelector(".viewport");
const frame = document.querySelector("iframe");
const statusText = document.querySelector("[role=status]");
const expand = document.querySelector("#expand");

const mobileWidth = { hero: 390, board: 610, card: 520, git: 600, preview: 680, library: 500 };
let scene = "hero";

function sceneURL() {
  const url = new URL(frame.dataset.src, location.href);
  url.searchParams.set("scene", scene);
  if (viewport.clientWidth < 650 && scene === "hero") url.searchParams.set("sidebar", "0");
  return url.href;
}

function fitClient() {
  const width = viewport.clientWidth;
  const scale = Math.min(1, width / (width < 650 ? mobileWidth[scene] : 1050));
  frame.style.width = width / scale + "px";
  frame.style.height = viewport.clientHeight / scale + "px";
  frame.style.transform = "scale(" + scale + ")";
}
new ResizeObserver(fitClient).observe(viewport);

// The client handles trusted input itself. Observe without intercepting that first click.
frame.addEventListener("load", () => {
  function takeOver(event) {
    if (event.isTrusted) {
      statusText.textContent = "You’re in control";
      demo.classList.add("driving");
    }
  }
  for (const type of ["pointerdown", "keydown"]) frame.contentWindow.addEventListener(type, takeOver, true);
  frame.contentWindow.addEventListener("keydown", escapeDemo);
});
frame.src = sceneURL();
function play(button) {
  for (const item of buttons) item.setAttribute("aria-pressed", String(item === button));
  drawRoots();
  demo.classList.remove("driving");
  statusText.textContent = "Click inside to take control";
  scene = button.dataset.scene;
  fitClient();
  frame.contentWindow.location.replace(sceneURL());
  demo.scrollIntoView({ block: "nearest" });
}
buttons.forEach((button) => button.addEventListener("click", () => play(button)));
document
  .querySelector("#replay")
  .addEventListener("click", () => play(buttons.find((button) => button.matches("[aria-pressed=true]"))));
function toggleSize() {
  const expanded = demo.classList.toggle("expanded");
  for (const element of document.querySelectorAll("header,.plate,footer")) element.inert = expanded;
  expand.setAttribute("aria-pressed", String(expanded));
  expand.setAttribute("aria-label", expanded ? "Collapse demo" : "Expand demo");
  expand
    .querySelector("path")
    .setAttribute(
      "d",
      expanded ? "M10 4v6H4m10-6v6h6M4 14h6v6m4 0v-6h6" : "M4 10V4h6m4 0h6v6m0 4v6h-6m-4 0H4v-6",
    );
}
function escapeDemo(event) {
  if (event.key === "Escape" && demo.classList.contains("expanded")) toggleSize();
}
expand.addEventListener("click", toggleSize);
addEventListener("keydown", escapeDemo);
