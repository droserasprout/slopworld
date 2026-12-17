const frame = document.querySelector(".demo iframe");
const statusText = document.querySelector("[role=status]");
const scenes = document.querySelectorAll("[data-scene]");
const expand = document.querySelector("#expand");

let loaded = false;
function play(scene) {
  for (const button of scenes) {
    button.setAttribute("aria-pressed", button.dataset.scene === scene);
  }
  statusText.textContent = "Demo playing";
  const sidebar = !(frame.clientWidth < 820 && scene === "hero");
  // Once the client is up, it switches scenes in place instead of loading again.
  if (loaded) {
    frame.contentWindow.postMessage(
      { type: "slop-demo-scene", scene, sidebar },
      location.origin,
    );
    return;
  }
  const url = new URL("../../app/demo.html", document.baseURI);
  url.searchParams.set("scene", scene);
  if (!sidebar) url.searchParams.set("sidebar", "0");
  frame.contentWindow.location.replace(url.href);
}

frame.addEventListener("load", () => {
  loaded = frame.contentWindow.location.pathname.endsWith("/demo.html");
  frame.contentWindow.addEventListener("keydown", (event) => {
    if (event.key === "Escape") expand.focus();
  });
  function takeOver(event) {
    if (event.isTrusted) statusText.textContent = "Your turn";
  }
  for (const type of ["pointerdown", "keydown"]) {
    frame.contentWindow.addEventListener(type, takeOver, { capture: true });
  }
});
for (const button of scenes) button.onclick = () => play(button.dataset.scene);
document.querySelector("#replay").onclick = () =>
  play(document.querySelector("[aria-pressed=true]").dataset.scene);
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
