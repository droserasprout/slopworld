const frame = document.querySelector("iframe");
const statusText = document.querySelector("strong");
const scenes = document.querySelectorAll("[data-scene]");
const expand = document.querySelector("#expand");
const compact = matchMedia("(max-width: 874px)");

function play(scene) {
	for (const button of scenes) {
		button.setAttribute("aria-pressed", button.dataset.scene === scene);
	}
	statusText.textContent = "Live demo";
	const url = new URL("../../app/demo.html", location.href);
	url.searchParams.set("scene", scene);
	if (compact.matches && scene !== "card") url.searchParams.set("sidebar", "0");
	frame.contentWindow.location.replace(url.href);
}

frame.addEventListener("load", () => {
	function takeOver(event) {
		if (event.isTrusted) statusText.textContent = "In control";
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

document.addEventListener("keydown", (event) => {
	if (event.key === "Escape" && document.body.classList.contains("expanded"))
		expand.click();
});

compact.addEventListener("change", () => {
	const scene = document.querySelector("[aria-pressed=true]").dataset.scene;
	if (scene !== "card" && statusText.textContent === "Live demo") play(scene);
});
