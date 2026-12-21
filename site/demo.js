const frame = document.querySelector(".demo iframe");
const statusText = document.querySelector("[role=status]");
const scenes = document.querySelectorAll("[data-scene]");
const expand = document.querySelector("#expand");

let loaded = false;
let showing = "hero";
/** Scenes the visitor has taken over: they stay as left until Replay. */
const taken = new Set();
function play(scene, replay = false) {
  showing = scene;
  if (replay) taken.clear();
  for (const button of scenes) {
    button.setAttribute("aria-pressed", button.dataset.scene === scene);
  }
  statusText.textContent = taken.has(scene) ? "Your turn" : "Demo playing";
  const sidebar = !(frame.clientWidth < 820 && scene === "hero");
  // Once the client is up, a tab brings its scene forward as it was left, and Replay
  // starts it over: neither loads the client again.
  if (loaded) {
    frame.contentWindow.postMessage(
      { type: "slop-demo-scene", scene, sidebar, replay },
      location.origin,
    );
    return;
  }
  const url = new URL("app/demo.html", document.baseURI);
  url.searchParams.set("scene", scene);
  if (!sidebar) url.searchParams.set("sidebar", "0");
  frame.contentWindow.location.replace(url.href);
}

// The client says when its first scene is on screen; the cover over it goes then, or a
// few seconds after it loads if that message never comes.
const demo = document.querySelector(".demo");
addEventListener("message", (event) => {
  if (event.origin === location.origin && event.source === frame.contentWindow && event.data?.type === "slop-demo-ready")
    demo.classList.add("ready");
});

// The hero's jukebox (pins.js): "play" or "toggle" the OST in the demo; a click before the
// client is up goes once it is.
let ost = "";
function sendOst() {
  frame.contentWindow.postMessage({ type: "slop-demo-ost", action: ost }, location.origin);
  ost = "";
}
document.addEventListener("slop-ost", (event) => {
  ost = event.detail;
  if (loaded) sendOst();
});

frame.addEventListener("load", () => {
  // Cloudflare Pages serves demo.html as /app/demo.
  loaded = /\/demo(\.html)?$/.test(frame.contentWindow.location.pathname);
  if (loaded && ost) sendOst();
  if (loaded) setTimeout(() => demo.classList.add("ready"), 3000);
  frame.contentWindow.addEventListener("keydown", (event) => {
    if (event.key === "Escape") expand.focus();
  });
  function takeOver(event) {
    if (!event.isTrusted) return;
    taken.add(showing);
    statusText.textContent = "Your turn";
  }
  for (const type of ["pointerdown", "keydown"]) {
    frame.contentWindow.addEventListener(type, takeOver, { capture: true });
  }
});
for (const button of scenes) button.onclick = () => play(button.dataset.scene);
document.querySelector("#replay").onclick = () => play(showing, true);
expand.onclick = () => {
  const full = document.body.classList.toggle("expanded");
  expand.title = full ? "Restore demo" : "Expand demo";
  expand.setAttribute("aria-label", expand.title);
  expand
    .querySelector("path")
    .setAttribute(
      "d",
      full
        ? "M2 7h5V2m6 0v5h5m0 6h-5v5m-6 0v-5H2"
        : "M3 8V3h5m4 0h5v5m0 4v5h-5m-4 0H3v-5",
    );
};
play("hero");
