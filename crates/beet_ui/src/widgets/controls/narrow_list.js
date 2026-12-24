// Narrows each `NarrowList` as its reader types and chooses, and keeps what they
// asked for in the address, so a link, a reload and the way back all open it as
// it was. `ENTRY`, the attribute an entry's values are in, `WORDS`, the name of
// the search field, and `LIST`, the list's class, are injected by the
// `NarrowList` widget.
//
// The terminal runs the native twin of the narrowing, `narrow_lists`: change one,
// change both. It has no address to keep.
(function () {
	function init(list) {
		const form = list.querySelector("form");
		const count = list.querySelector("output");
		const entries = [...list.querySelectorAll(`[${ENTRY}]`)].map((node) => ({
			node,
			text: node.textContent.toLowerCase(),
			fields: JSON.parse(node.getAttribute(ENTRY)),
		}));
		const controls = [...form.elements].filter((control) => control.name);
		const asked = new URLSearchParams(globalThis.location.search);
		for (const control of controls) {
			if (!asked.has(control.name)) continue;
			control.value = asked.get(control.name);
			// a value no option has leaves a select blank, which asks for nothing
			if (control.selectedIndex === -1) control.selectedIndex = 0;
		}

		const apply = () => {
			const wanted = controls.map(({ name, value }) => [name, value.trim()])
				.filter(([, value]) => value);
			let shown = 0;
			for (const { node, text, fields } of entries) {
				node.hidden = !wanted.every(([name, value]) =>
					name === WORDS
						? value.toLowerCase().split(/\s+/).every((word) =>
							text.includes(word)
						)
						: fields[name]?.includes(value)
				);
				if (!node.hidden) shown += 1;
			}
			count.textContent = `${shown} of ${entries.length}`;
			return wanted;
		};
		const keep = (wanted) => {
			const url = new URL(globalThis.location);
			for (const { name } of controls) url.searchParams.delete(name);
			for (const [name, value] of wanted) url.searchParams.set(name, value);
			globalThis.history.replaceState(globalThis.history.state, "", url);
		};
		form.addEventListener("input", () => keep(apply()));
		form.addEventListener("submit", (event) => event.preventDefault());
		apply();
	}

	// the script sits in its list, after its entries
	init(document.currentScript.closest(`.${LIST}`));
})();
