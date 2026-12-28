const frame = document.querySelector(".demo iframe");
const statusText = document.querySelector("[role=status]");
const scenes = document.querySelectorAll("[data-scene]");
const expand = document.querySelector("#expand");

let loaded = false;
let showing = "hero";
/** Scenes the visitor has taken over: they stay as left until Replay. */
const taken = new Set();
let ready = false;
function showStatus() {
  statusText.textContent = !ready ? "Demo loading" : taken.has(showing) ? "Demo paused" : "Demo playing";
}
function play(scene, replay = false) {
  showing = scene;
  if (replay) taken.clear();
  for (const button of scenes) {
    button.setAttribute("aria-pressed", button.dataset.scene === scene);
  }
  showStatus();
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
function reveal() {
  ready = true;
  demo.classList.add("ready");
  showStatus();
}
addEventListener("message", (event) => {
  if (event.origin === location.origin && event.source === frame.contentWindow && event.data?.type === "slop-demo-ready")
    reveal();
});

// The hero's jukebox (pins.js) plays the OST in the demo or pauses it; a click before the
// client is up goes once it is.
let ost = false;
function sendOst() {
  frame.contentWindow.postMessage({ type: "slop-demo-ost" }, location.origin);
  ost = false;
}
document.addEventListener("slop-ost", () => {
  ost = true;
  if (loaded) sendOst();
});

frame.addEventListener("load", () => {
  // Cloudflare Pages serves demo.html as /app/demo.
  loaded = /\/demo(\.html)?$/.test(frame.contentWindow.location.pathname);
  if (loaded && ost) sendOst();
  if (loaded) setTimeout(reveal, 3000);
  frame.contentWindow.addEventListener("keydown", (event) => {
    if (event.key === "Escape") expand.focus();
  });
  function takeOver(event) {
    if (!event.isTrusted) return;
    taken.add(showing);
    showStatus();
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
