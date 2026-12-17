const stage = document.querySelector(".stage");
const frame = stage.querySelector("iframe");
const scenes = document.querySelectorAll("[data-scene]");
const statusLabel = document.querySelector('[role="status"]');
let scene = "hero";
let compact;

function replay() {
  statusLabel.textContent = "Interactive demo";
  for (const button of scenes) button.setAttribute("aria-pressed", button.dataset.scene === scene);
  const url = "../../app/demo.html?scene=" + scene;
  document.querySelector("#expand").href = url;
  frame.contentWindow.location.replace(url + (compact ? "&sidebar=0" : ""));
}

frame.addEventListener("load", () => {
  function takeControl() {
    frame.contentWindow.postMessage("slop-demo-drive", location.origin);
    statusLabel.textContent = "You’re in control";
  }
  for (const event of ["pointerdown", "keydown"]) {
    frame.contentDocument.addEventListener(event, takeControl, { capture: true, once: true });
  }
});

for (const button of scenes)
  button.onclick = () => {
    scene = button.dataset.scene;
    replay();
  };
document.querySelector("#replay").onclick = replay;

new ResizeObserver(() => {
  const width = stage.clientWidth;
  const narrow = width < 600;
  const logicalWidth = narrow ? Math.max(390, width) : Math.min(1180, Math.max(940, Math.round(width * 1.1)));
  frame.width = logicalWidth;
  frame.height = narrow ? 560 : Math.round((logicalWidth * 9) / 16);
  frame.style.transform = "scale(" + width / logicalWidth + ")";
  stage.style.height = (frame.height * width) / logicalWidth + "px";
  if (narrow !== compact) {
    compact = narrow;
    replay();
  }
}).observe(stage);
