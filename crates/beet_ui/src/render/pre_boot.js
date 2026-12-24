// What a served page does before any wasm arrives, `PreBoot::script`: it holds
// each event for the runtime that will answer it, shows a cell's formula as it
// is typed in, and asks for the page's full runtime. Rust names, before it,
// what it reads: `SERVED`, `FORMULA`, `INTENT`, `GLOBAL`, and `LOADER`, the
// module that boots the page's full runtime, empty where the page is booting
// it already and `null` where it has none.

/** The events held for a runtime, in the order they were made. */
const queue = [];

let isBooting = LOADER === "";

/** Boot the page's full runtime, once, and have it answer `event`. */
const boot = (event) => {
	if (event) queue.push(event);
	if (isBooting) return;
	isBooting = true;
	const script = document.createElement("script");
	script.type = "module";
	script.textContent = LOADER;
	document.head.append(script);
};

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

/** Boot where `event` is at an element that is the intent to. */
const wake = (event) => {
	const isIntent = event.target?.closest?.(`[${INTENT}]`) || cellOf(event);
	if (isIntent && LOADER !== null) boot();
};

const listeners = {
	click(event) {
		queue.push(event);
		wake(event);
	},
	toggle: wake,
	// a page no runtime is coming to sends its forms as any page does
	submit(event) {
		if (!isBooting) return;
		event.preventDefault();
		queue.push(event);
	},
	focusin(event) {
		wake(event);
		const cell = cellOf(event);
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
for (const name in listeners) addEventListener(name, listeners[name], true);

globalThis[GLOBAL] = {
	queue,
	...(LOADER !== null && { boot }),
	/** Hand the queue to the world, which hears every event from here. */
	take() {
		for (const name in listeners) {
			removeEventListener(name, listeners[name], true);
		}
		this.page?.stop?.();
		delete globalThis[GLOBAL];
		return queue;
	},
};
