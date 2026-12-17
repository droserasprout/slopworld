const screenBox = document.querySelector(".screen");
const expand = document.querySelector("#expand");
const replay = document.querySelector("#replay");
const statusText = document.querySelector("[role=status]");
const scenes = document.querySelectorAll("[data-scene]");
let scene = "hero";

function resize() {
	const width = screenBox.clientWidth;
	const frame = screenBox.firstElementChild;
	const logical = width < 680 ? Math.max(420, width) : Math.max(1152, width);
	const scale = width / logical;
	frame.width = logical;
	frame.height = Math.round(
		Math.min(innerHeight * 0.77, width < 680 ? 640 : width * 0.61) / scale,
	);
	frame.style.transform = `scale(${scale})`;
	screenBox.style.height = `${frame.height * scale + 2}px`;
}

function play() {
	const frame = document.createElement("iframe");
	expand.href = "../../app/demo.html?scene=" + scene;
	frame.src =
		expand.href + (innerWidth < 740 && scene === "hero" ? "&sidebar=0" : "");
	frame.title = "SlopWorld interactive workspace";
	statusText.textContent = "Select the demo to take control";
	frame.addEventListener("load", () => {
		const client = frame.contentWindow;
		const preferences = client.slopApp?.services.preferences;
		preferences?.set("shared", "colorMode", "dark");
		preferences?.set("shared", "uiThemeDark", "slopworld-moss");
		function takeControl() {
			client.postMessage("slop-demo-drive", location.origin);
			statusText.textContent = "You’re in control · Esc to leave";
		}
		client.addEventListener("pointerdown", takeControl, {
			capture: true,
			once: true,
		});
		client.addEventListener(
			"keydown",
			(event) => {
				if (event.key === "Escape") replay.focus();
				else takeControl();
			},
			true,
		);
	});
	screenBox.replaceChildren(frame);
	resize();
}

for (const button of scenes)
	button.onclick = () => {
		for (const option of scenes)
			option.setAttribute("aria-pressed", option === button);
		scene = button.dataset.scene;
		play();
	};
replay.onclick = play;
window.addEventListener("resize", resize);
play();
