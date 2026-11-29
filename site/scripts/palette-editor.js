// The palette editor on `docs/design/color_schemes`: a color field per theme
// key, each change stored as the visitor's theme (`BeetTheme.store`), which
// recolors every page in this browser.
//
// Each key is a clone of the page's `data-prototype` label around a
// `<ColorField/>`, so the page decides every class and this script names none.
(() => {
	const editor = document.getElementById("palette-editor");
	const note = document.getElementById("palette-note");
	const prototype = document.querySelector('#palette-prototypes [data-prototype="key"]');
	const inputs = Object.fromEntries(
		BeetTheme.PALETTES.map(palette => {
			const label = prototype.cloneNode(true);
			label.removeAttribute("data-prototype");
			const input = label.querySelector("input[type=color]");
			input.id = `palette-${palette}`;
			label.append(palette);
			editor.append(label);
			return [palette, input];
		}),
	);
	// one store at a time, the latest keys winning, so a dragged picker keeps up
	let pending = null;
	let storing = false;

	async function store(keys) {
		pending = keys;
		if (storing) return;
		storing = true;
		while (pending) {
			const next = pending;
			pending = null;
			try {
				await BeetTheme.store(next);
				note.textContent = "";
			} catch (err) {
				note.textContent = `A changed key needs the color library, which failed to load: ${err.message}`;
			}
		}
		storing = false;
	}

	function load() {
		const keys = BeetTheme.keys();
		for (const [palette, input] of Object.entries(inputs)) input.value = keys[palette];
	}

	editor.oninput = () =>
		store(Object.fromEntries(Object.entries(inputs).map(([palette, input]) => [palette, input.value])));
	document.getElementById("palette-reset").onclick = () => {
		const { keys } = BeetTheme.server();
		store(Object.fromEntries(BeetTheme.PALETTES.map(palette => [palette, keys[palette].toLowerCase()])));
	};
	// a change from another tab
	document.addEventListener("beet-preferences", load);
	load();
})();
