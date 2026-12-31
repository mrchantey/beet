// The keys a page booting at once claims an intent by, held for its runtime:
// `PreBoot::script`'s listener that queues one an element's attribute names,
// and each pressed after it, which is typed wherever that one leaves the focus.
// Rust names what it reads before it, `KEY_INTENTS`, that attribute,
// `MODIFIERS`, those a key is held with, in the order they are written, and
// `OWNS`, the elements whose bare keys are the browser's, and `extras` is what
// listens already.

const { keydown: earlier } = extras;

let isHolding = false;

/** Whether an element of the page claims the key of `event`. */
const isClaimed = ({ key, code, target }, held) => {
	const isBare = held.every((name) => name === "Shift");
	const isTyped = target.isContentEditable || target.matches?.(OWNS);
	if (isBare && isTyped) return false;
	const control = /^[a-z]$/i.test(key)
		? `Key${key.toUpperCase()}`
		: (code || key).replace(/^NumpadEnter$/, "Enter");
	const keys = [...held, control].join("+");
	return !!document.querySelector(
		`[${KEY_INTENTS}~=${JSON.stringify(keys)}]`,
	);
};

extras.keydown = (event) => {
	earlier?.(event);
	const { key, defaultPrevented } = event;
	if (defaultPrevented || ["Control", "Alt", "Shift", "Meta"].includes(key)) {
		return;
	}
	const held = MODIFIERS.filter((name) =>
		event.getModifierState(name === "Super" ? "Meta" : name)
	);
	const isBrowsers = held.includes("Control") || held.includes("Super");
	if (!isClaimed(event, held) && (!isHolding || isBrowsers)) return;
	isHolding = true;
	event.preventDefault();
	queue.push(event);
};
