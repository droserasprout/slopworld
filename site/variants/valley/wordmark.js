// Each integer is one row of the hand-lettered masthead, read from the left.
const letters = {
	S: [62, 127, 99, 96, 62, 3, 99, 127, 62],
	l: [14, 14, 6, 6, 6, 6, 6, 7, 3],
	o: [0, 0, 30, 63, 51, 51, 51, 63, 30],
	p: [0, 0, 62, 63, 51, 51, 51, 63, 62, 48, 48],
	W: [387, 387, 387, 387, 411, 411, 511, 255, 102],
	r: [0, 0, 55, 63, 56, 48, 48, 48, 48],
	d: [3, 3, 31, 63, 51, 51, 51, 63, 31],
};
const heading = document.querySelector("h1 span");
let offset = 0;
let path = "";
for (const letter of heading.textContent) {
	const rows = letters[letter];
	const width = Math.max(...rows).toString(2).length;
	rows.forEach((row, y) => {
		for (let x = 0; x < width; x++) {
			if (row & (1 << (width - x - 1)))
				path += "M" + (offset + x) + " " + y + "h1v1h-1Z";
		}
	});
	offset += width + 1;
}
heading.setAttribute("aria-label", heading.textContent);
heading.innerHTML =
	'<svg aria-hidden="true" viewBox="0 0 ' +
	(offset - 1) +
	' 11" shape-rendering="crispEdges"><path fill="currentColor" d="' +
	path +
	'"/></svg>';
