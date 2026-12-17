const frame = document.querySelector("iframe");
const screenBox = frame.parentElement;
const panel = document.querySelector("section");
const expand = document.querySelector("#expand");
const scenes = document.querySelectorAll("[data-scene]");
const hint = document.querySelector(".status span");
let scene = "hero";

function fit() {
  const width = screenBox.clientWidth;
  const mobile = width < 700;
  const minimum = { hero: 390, board: 620, card: 520, git: 600, preview: 680, library: 520 };
  const scale = Math.min(1, width / (mobile ? minimum[scene] : 1080));
  frame.style.width = width / scale + "px";
  frame.style.height = screenBox.clientHeight / scale + "px";
  frame.style.transform = "scale(" + scale + ")";
}
new ResizeObserver(fit).observe(screenBox);

function play() {
  fit();
  hint.textContent = "Click inside to take over";
  for (const button of scenes) button.setAttribute("aria-pressed", button.dataset.scene === scene);
  const compact = screenBox.clientWidth < 700 && ["hero", "board"].includes(scene);
  frame.contentWindow.location.replace("../../app/demo.html?scene=" + scene + (compact ? "&sidebar=0" : ""));
}

frame.addEventListener("load", () => {
  const client = frame.contentWindow;
  const prefs = client.slopApp?.services.preferences;
  prefs?.set("shared", "uiThemeDark", "slopworld-moss");
  prefs?.set("shared", "colorMode", "dark");
  function drive(event) {
    if (event.isTrusted) hint.textContent = "You have control";
  }
  // The demo handles trusted input itself. Observe it without intercepting the click.
  client.addEventListener("pointerdown", drive, true);
  client.addEventListener("keydown", drive, true);
  client.addEventListener("keydown", escapePanel);
});
for (const button of scenes)
  button.onclick = () => {
    scene = button.dataset.scene;
    play();
  };
document.querySelector("#replay").onclick = play;
expand.onclick = () => {
  const active = panel.classList.toggle("large");
  expand.setAttribute("aria-pressed", active);
  expand.title = active ? "Restore demo" : "Expand demo";
  expand.setAttribute("aria-label", expand.title);
};
function escapePanel(event) {
  if (event.key === "Escape" && panel.classList.contains("large")) expand.click();
}
addEventListener("keydown", escapePanel);
play();
