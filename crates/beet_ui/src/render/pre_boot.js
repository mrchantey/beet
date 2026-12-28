// What a served page does before any wasm arrives, `PreBoot::script`: it holds
// each event for the runtime that will answer it, and asks for the page's full
// runtime. Rust names, before it, what it reads: `INTENT`, the
// selector of what a reach for boots it, `GLOBAL`, `LOADER`,
// the module that boots the page's full runtime, empty where the page is
// booting it already and `null` where it has none, and `extras`, the listeners
// of `pre_boot_cells.js` where the page may hold a cell and of
// `pre_boot_keys.js` where an element of it claims a key.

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

/** Boot where `event` is at an element that is the intent to. */
const wake = (event) => {
	if (LOADER && event.target?.closest?.(INTENT)) boot();
};

const listeners = {
	click(event) {
		queue.push(event);
		wake(event);
	},
	toggle: wake,
	// a page no runtime is coming to sends its forms as any page does, as does
	// a server island, whose content no runtime paints
	submit(event) {
		if (!isBooting || event.target.closest("beet-island")) return;
		event.preventDefault();
		queue.push(event);
	},
	...extras,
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
		delete globalThis[GLOBAL];
		return queue;
	},
};
