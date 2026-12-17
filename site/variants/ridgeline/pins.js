// Pin the labels to figures in the scene, which is cropped to cover its box around
// the focus point given in its URL (bottom-aligned, like the scene's ?bg mode).
// ?pins=dots or ?pins=plain tries a lighter label style than the default boxes.
const style = new URLSearchParams(location.search).get("pins");
if (style) document.documentElement.dataset.pins = style;

const scene = document.querySelector(".scene");
const pins = document.querySelectorAll(".pins [data-x]");
const focus = Number(new URL(scene.src).searchParams.get("focus") ?? 72) / 100;
function place() {
  const w = scene.clientWidth;
  const h = scene.clientHeight;
  if (!w || !h) return;
  const s = Math.max(w / 912, h / 392);
  const left = (w - 912 * s) * focus;
  const top = h - 392 * s;
  for (const pin of pins) {
    const x = left + pin.dataset.x * s;
    const y = top + pin.dataset.y * s;
    pin.style.setProperty("--x", x + "px");
    pin.style.setProperty("--y", y + "px");
    pin.hidden = x < 0 || x > w || y < 0 || y > h;
  }
}
new ResizeObserver(place).observe(scene);
place();
