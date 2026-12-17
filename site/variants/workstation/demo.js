const frame = document.querySelector("iframe");
const buttons = document.querySelectorAll("[data-scene]");
const expand = document.querySelector("#expand");
const mode = document.querySelector('[role="status"] b');
const hint = document.querySelector("#hint");
const instruction = hint.textContent;

new ResizeObserver(([entry]) => {
  const width = entry.contentRect.width;
  const logicalWidth = Math.min(1152, Math.max(800, Math.ceil(width / 12) * 16));
  frame.width = logicalWidth;
  frame.height = logicalWidth * 9 / 16;
  frame.style.transform = `scale(${width / logicalWidth})`;
}).observe(frame.parentElement);

// Mirror the demo client's handoff without intercepting its first interaction.
frame.addEventListener("load", () => {
  function takeOver(event) {
    if (!event.isTrusted) return;
    mode.textContent = "In control";
    hint.textContent = "Replay to reset the demo";
    frame.contentWindow.removeEventListener("pointerdown", takeOver, true);
    frame.contentWindow.removeEventListener("keydown", takeOver, true);
  }
  frame.contentWindow.addEventListener("pointerdown", takeOver, true);
  frame.contentWindow.addEventListener("keydown", takeOver, true);
});

function replay() {
  mode.textContent = "Live demo";
  hint.textContent = instruction;
  frame.contentWindow.location.replace(expand.href);
  document.querySelector(".controls").scrollIntoView({ block: "nearest" });
}

for (const button of buttons) {
  button.addEventListener("click", () => {
    for (const item of buttons) item.setAttribute("aria-pressed", item === button);
    expand.href = "../../app/demo.html?scene=" + button.dataset.scene;
    replay();
  });
}
document.querySelector("#replay").addEventListener("click", replay);
