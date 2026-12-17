const frame = document.querySelector("iframe");
const screenBox = frame.parentElement;
const scenes = document.querySelectorAll("[data-scene]");
const mode = document.querySelector("#mode");
const hint = document.querySelector("#hint");
const expand = document.querySelector("#expand");

new ResizeObserver(([entry]) => {
  const width = entry.contentRect.width;
  const logicalWidth = Math.max(
    800,
    Math.min(1056, Math.ceil((width * 1.12) / 16) * 16),
  );
  frame.width = logicalWidth;
  frame.height = Math.round(entry.contentRect.height * logicalWidth / width);
  frame.style.transform = `scale(${width / logicalWidth})`;
}).observe(screenBox);

frame.addEventListener("load", () => {
  function takeControl(event) {
    if (!event.isTrusted) return;
    mode.textContent = "Manual";
    hint.textContent = "Replay to reset";
    frame.contentWindow.removeEventListener("pointerdown", takeControl, true);
    frame.contentWindow.removeEventListener("keydown", takeControl, true);
  }
  frame.contentWindow.addEventListener("pointerdown", takeControl, true);
  frame.contentWindow.addEventListener("keydown", takeControl, true);
});

function play(scene) {
  scenes.forEach((button) =>
    button.setAttribute("aria-pressed", button.dataset.scene === scene),
  );
  mode.textContent = "Demo";
  hint.textContent = "Click to take control";
  expand.href = "../../app/demo.html?scene=" + scene;
  frame.contentWindow.location.replace(expand.href);
  document.querySelector(".controls").scrollIntoView({ block: "nearest" });
}
scenes.forEach((button) =>
  button.addEventListener("click", () => play(button.dataset.scene)),
);
document
  .querySelector("#replay")
  .addEventListener("click", () =>
    play(document.querySelector("[aria-pressed=true]").dataset.scene),
  );
