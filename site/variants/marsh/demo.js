// Scene switcher, replay, take-over and expand for the scripted demo client.
const frame = document.querySelector("iframe");
const status = document.querySelector(".status b");
const hint = document.querySelector("#hint");
const scenes = [...document.querySelectorAll("[data-scene]")];
const expand = document.querySelector("#expand");
// The demo client stops its replay when the page posts this (see web/src/demo/scenes.ts).
const DRIVE = "slop-demo-drive";

function driving(on) {
	document.body.classList.toggle("driving", on);
	status.textContent = on ? "You’re driving" : "Replaying";
}

function play(scene) {
	for (const button of scenes) {
		const on = button.dataset.scene === scene;
		button.setAttribute("aria-pressed", on);
		if (on) hint.textContent = button.dataset.hint;
	}
	driving(false);
	const url = new URL("../../app/demo.html", location.href);
	url.searchParams.set("scene", scene);
	if (frame.clientWidth < 820 && scene === "hero")
		url.searchParams.set("sidebar", "0");
	frame.contentWindow.location.replace(url.href);
}

const current = () =>
	document.querySelector(".scenes [aria-pressed=true]").dataset.scene;

frame.addEventListener("load", () => {
	const win = frame.contentWindow;
	for (const type of ["pointerdown", "keydown"]) {
		win.addEventListener(
			type,
			(event) => event.isTrusted && driving(true),
			{ capture: true },
		);
	}
});

for (const button of scenes) button.onclick = () => play(button.dataset.scene);
document.querySelector("#replay").onclick = () => play(current());
document.querySelector("#drive").onclick = () => {
	frame.contentWindow.postMessage(DRIVE, location.origin);
	driving(true);
	frame.focus();
};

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

// Number keys pick a scene while focus is on the page, not inside the demo.
addEventListener("keydown", (event) => {
	if (event.altKey || event.ctrlKey || event.metaKey) return;
	if (event.key === "Escape" && document.body.classList.contains("expanded"))
		return expand.click();
	const button = scenes[Number(event.key) - 1];
	if (button) button.click();
});

play("board");
