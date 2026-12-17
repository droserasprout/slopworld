const scenes = [
  {
    id: "hero", branch: "main", label: "Terminals",
    art: `<path d="m90 0 60 27 28-13m92 8 30-14-18-8 28-13 31 14M141-25l33-15 46 21"/>
      <g transform="matrix(1 .45 0 1 149 -68)">
        <path class="edge" d="M0 0l9-8h122v74l-9 8"/>
        <rect width="122" height="74" rx="3" fill="#1c1d14" stroke-width="2"/>
        <path d="M0 15h122m0-15 9-8"/>
        <path stroke-width="4" stroke-dasharray="4 4" d="M7 8h21"/>
        <path stroke-width="4" d="m14 30 12 10-12 10m18 0h18"/>
        <path stroke-width="2" d="M64 31h40M64 40h22m4 0h18M64 49h30" opacity=".7"/>
      </g>`
  },
  {
    id: "board", branch: "feat/ui", label: "Board",
    art: `<use href="#tile" x="103" y="2"/><use href="#tile" x="162" y="28"/>
      <use href="#tile" x="215" y="5"/><use href="#tile" x="267" y="-18"/>
      <path d="m186 5 13 6m71 18 40-18 16 7" stroke-dasharray="3 3"/>`
  },
  {
    id: "git", branch: "fix/cli", label: "Git review",
    art: `<path d="m106 1 112 50 112-50M162 26l43-19h34l56-25" stroke-width="3"/>
      ${[[106,1],[162,26],[218,51],[274,26],[330,1],[239,7],[295,-18]].map(([x,y]) =>
        `<g transform="translate(${x} ${y})"><path class="edge" d="M-11-5v6a11 5 0 0 0 22 0v-6"/><ellipse rx="11" ry="5" cy="-5" class="surface" stroke-width="2"/></g>`).join("")}`
  }
];

// Draw the farthest worktree first so the front edges occlude the next plane.
const layers = document.querySelector("#layers");
layers.innerHTML = scenes.map(({id, branch, label, art}, index) =>
  `<g class="layer" transform="translate(0 ${114 + index * 100})" role="button"
      tabindex="0" data-scene="${id}" aria-label="${branch} — show ${label}">
    <use href="#plate"/>${art}
    <path d="M368-4h31l21-21h19"/>
    <circle cx="368" cy="-4" r="3" fill="currentColor"/>
    <rect x="413" y="-55" width="164" height="80" fill="transparent" stroke="none"/>
    <g fill="currentColor" stroke="none">
      <text x="449" y="-21">0${index+1} / ${label.toUpperCase()}</text>
      <text x="473" y="3" class="name">${branch}</text>
    </g>
    <use href="#branch" x="448" y="-12" width="18" height="18" stroke-width="1.6"/>
  </g>`).reverse().join("");

const frame = document.querySelector("iframe");
const statusText = document.querySelector("#status");
const selectors = document.querySelectorAll("[data-scene]");
const mobile = matchMedia("(max-width: 700px)");
let active = "hero";

function play(scene) {
  active = scene;
  for (const control of selectors) {
    control.setAttribute("aria-pressed", control.dataset.scene === active);
  }
  statusText.textContent = "Click inside to take control";
  const url = "../../app/demo.html?scene=" + active;
  document.querySelector("#open").href = url;
  frame.contentWindow.location.replace(url + (mobile.matches ? "&sidebar=0" : ""));
}

frame.addEventListener("load", () => {
  function takeControl(event) {
    if (event.isTrusted) statusText.textContent = "You're in control";
  }
  for (const type of ["pointerdown", "keydown"]) {
    frame.contentWindow.addEventListener(type, takeControl, true);
  }
});

for (const control of selectors) {
  control.addEventListener("click", () => {
    play(control.dataset.scene);
    if (control.matches(".layer")) document.querySelector("#demo").scrollIntoView({block:"nearest"});
  });
  if (control.matches(".layer")) {
    control.addEventListener("keydown", event => {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        control.dispatchEvent(new MouseEvent("click"));
      }
    });
  }
}
document.querySelector("#replay").onclick = () => play(active);
new ResizeObserver(([entry]) => {
  const {width, height} = entry.contentRect;
  const scale = Math.min(1, width / (mobile.matches ? 610 : 1160));
  frame.style.width = width / scale + "px";
  frame.style.height = height / scale + "px";
  frame.style.transform = "scale(" + scale + ")";
}).observe(frame.parentElement);
play(active);
