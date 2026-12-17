const svg = (parent, path) => {
  const element = document.createElementNS(
    "http://www.w3.org/2000/svg",
    "path",
  );
  element.setAttribute("d", path);
  document.getElementById(parent).append(element);
  return element;
};

for (let i = 0; i < 20; i++) {
  svg("blades", "M-3 -12Q-16 -28 -5 -45L4 -45Q-10 -23 2 -12Z").setAttribute(
    "transform",
    `rotate(${18 * i})`,
  );
}

// Project each row out toward the front lip. The section cuts through the right keys.
const rows = [
  [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
  [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2],
  [1.5, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1.5],
  [1.8, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.2],
  [2.3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.7],
  [1.2, 1.2, 1.2, 6, 1.2, 1.2, 1, 1, 1],
];
rows.forEach((row, i) => {
  const y = 520 + 9.5 * i;
  let x = 120 - i * 3.8;
  for (const units of row) {
    const w = units * (40 + i * 0.45);
    if (x + w > (i < 3 ? 720 : 700)) break;
    const dx = (x - 480) / 110;
    svg(
      "keys",
      `M${x} ${y}h${w - 4}l${dx} 6.8h${4 - w}Z m${dx + 3} 4h${w - 10}`,
    );
    x += w;
  }
});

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
    Math.min(1152, Math.ceil((width * 1.5) / 16) * 16),
  );
  frame.width = logicalWidth;
  frame.height = (logicalWidth * 9) / 16;
  frame.style.transform = `scale(${width / logicalWidth})`;
}).observe(screenBox);

frame.addEventListener("load", () => {
  function takeControl(event) {
    if (!event.isTrusted) return;
    mode.textContent = "You’re in control";
    hint.textContent = "Replay resets the sample workspace";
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
  mode.textContent = "Interactive demo";
  hint.textContent = "Click the screen to take control";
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
