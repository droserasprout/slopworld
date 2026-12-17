const captions = {
  hero: "In this scripted session, the reviewer spots a missing test for dangling symlinks.",
  card: "Open SW-42 in the Doing column. The report links the failed launch, the worktree and the test checklist.",
  git: "Compare the path check in presets.rs with the launch plan in plan.rs. Select a file to inspect its diff.",
  board:
    "Follow SW-42 into Review. Open the card to revisit the checklist and linked worktree.",
};

const viewport = document.querySelector(".viewport");
const frame = viewport.querySelector("iframe");
const statusText = document.querySelector("#status");
const chapters = document.querySelectorAll("[data-scene]");
const full = document.querySelector("#full");
let scene = "hero";

function fit() {
  const width = viewport.clientWidth;
  const logicalWidth =
    width < 580
      ? { hero: 430, card: 540, board: 680, git: 600 }[scene]
      : Math.max(width, 1040);
  const scale = width / logicalWidth;
  frame.style.width = logicalWidth + "px";
  frame.style.height = Math.ceil(viewport.clientHeight / scale) + "px";
  frame.style.transform = "scale(" + scale + ")";
}
new ResizeObserver(fit).observe(viewport);

function takeOver(event) {
  if (!event.isTrusted) return;
  frame.contentWindow.postMessage("slop-demo-drive", location.origin);
  statusText.textContent = "You’re in control";
}
frame.addEventListener("load", () => {
  for (const type of ["pointerdown", "keydown"]) {
    frame.contentWindow.addEventListener(type, takeOver, true);
  }
});

function replay() {
  statusText.textContent = "Click to take over";
  fit();
  full.href = "../../app/demo.html?scene=" + scene;
  const compact =
    viewport.clientWidth < 580 && (scene === "hero" || scene === "git");
  const url = full.href + (compact ? "&sidebar=0" : "");
  if (frame.hasAttribute("src")) frame.contentWindow.location.replace(url);
  else frame.src = url;
}
replay();
document.querySelector("#replay").addEventListener("click", replay);
chapters.forEach((button) =>
  button.addEventListener("click", () => {
    scene = button.dataset.scene;
    chapters.forEach((item) =>
      item.setAttribute("aria-pressed", item === button),
    );
    document.querySelector("figcaption small").textContent =
      "Fig. " + button.querySelector("small").textContent;
    document.querySelector("figcaption span").textContent = captions[scene];
    replay();
  }),
);
