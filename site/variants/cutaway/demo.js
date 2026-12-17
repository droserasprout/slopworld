const namespace = "http://www.w3.org/2000/svg";
function path(id, d) {
  const shape = document.createElementNS(namespace, "path");
  shape.setAttribute("d", d);
  document.getElementById(id).append(shape);
  return shape;
}
for (let i = 0; i < 30; i++) {
  path("rotor", "M0-16Q-21-41-8-58L0-59Q-16-42 3-16Z")
    .setAttribute("transform", "rotate(" + i * 12 + ")");
}

// Project key corners independently so the gaps converge toward the hinge.
const rows = [
  Array(18).fill(1),
  [...Array(13).fill(1), 2],
  [1.5, ...Array(12).fill(1), 1.5],
  [1.8, ...Array(11).fill(1), 2.2],
  [2.3, ...Array(10).fill(1), 2.7],
  [1.3, 1.3, 1.3, 6, 1.3, 1.3, 1, 1.5],
];
rows.forEach((row, i) => {
  let x = 130;
  const y = 544 + i * 11;
  const unit = 740 / row.reduce((a,b) => a+b);
  const project = (x,y) => 500 + (x-500) * (1+(y-544)/1000);
  for (const size of row) {
    const right = x + size * unit - 4;
    if (project(right,y) > [697,692,694,675,674,659][i]) break;
    const leftFront = project(x,y+7);
    const rightFront = project(right,y+7);
    path("keys", `M${project(x,y)} ${y}H${project(right,y)}L${rightFront} ${y+7}H${leftFront}Z M${leftFront} ${y+7}v2H${rightFront}v-2`);
    x += unit * size;
  }
});

// Each callout terminates on the display bezel.
document.querySelectorAll("strong").forEach((number,i) => {
  const line = document.createElementNS(namespace,"svg");
  line.setAttribute("viewBox","0 0 100 40");
  line.setAttribute("preserveAspectRatio","none");
  line.setAttribute("aria-hidden","true");
  const end = [38,20,2][i%3];
  line.innerHTML = `<path d="M0 20H44L66 ${end}H100"/><circle cx="100" cy="${end}" r="3"/>`;
  number.append(line);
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
  mode.textContent = "Live demo";
  hint.textContent = "Click the screen to take over";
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
