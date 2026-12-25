// The table cells of a page a person may type in, before any wasm arrives:
// `PreBoot::script`'s listeners that show a cell's formula as it takes the
// focus and its result as it loses it, and ask for the page's full runtime.
// Rust names what it reads before it, `SERVED` and `FORMULA`, and `boot` is
// `pre_boot.js`'s.

/** The table cell a person may type in that `event` is at, if any. */
const cellOf = ({ target }) =>
	target?.matches?.(
			"td[contenteditable=plaintext-only],th[contenteditable=plaintext-only]",
		)
		? target
		: undefined;

/** The formula a cell shows the result of, `null` where it has none. */
const sourceOf = (cell) => {
	const source = cell.getAttribute(FORMULA);
	return source === null || source.trimStart().startsWith("=")
		? source
		: `=${source}`;
};

const extras = {
	focusin(event) {
		const cell = cellOf(event);
		if (cell) boot();
		if (!cell || cell[SERVED] !== undefined) return;
		cell[SERVED] = cell.textContent;
		const source = sourceOf(cell);
		if (source === null) return;
		cell.textContent = source;
		getSelection().selectAllChildren(cell);
		getSelection().collapseToEnd();
	},
	focusout(event) {
		const cell = cellOf(event);
		if (!cell || cell.textContent !== (sourceOf(cell) ?? cell[SERVED])) return;
		cell.textContent = cell[SERVED];
		delete cell[SERVED];
	},
	keydown(event) {
		if (event.key !== "Enter" || event.isComposing || !cellOf(event)) return;
		event.preventDefault();
		event.target.blur();
	},
};
