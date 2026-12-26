// The keys the elements of a page claim, before any runtime arrives and for as
// long as no full one does: `PreBoot::script`'s listener that clicks the
// element whose `aria-keyshortcuts` names the key pressed. Rust names what it
// reads before it, `SHORTCUTS`, that attribute, and `OWNS_KEYS`, the elements
// whose keys are the browser's, and `extras` is what listens already.

/** The names of a shortcut's keys, in one order. */
const keysOf = (shortcut) => shortcut.toLowerCase().split("+").sort().join("+");

const { keydown: before } = extras;

extras.keydown = (event) => {
	before?.(event);
	const { key, target } = event;
	if (target.isContentEditable || target.matches?.(OWNS_KEYS)) return;
	const held = ["Control", "Alt", "Shift", "Meta"].filter((name) =>
		event.getModifierState(name)
	);
	const pressed = keysOf([...held, key === " " ? "Space" : key].join("+"));
	const claimant = [...document.querySelectorAll(`[${SHORTCUTS}]`)].find(
		(element) =>
			element.getAttribute(SHORTCUTS).split(/\s+/).some((shortcut) =>
				keysOf(shortcut) === pressed
			),
	);
	if (!claimant) return;
	event.preventDefault();
	claimant.click();
};
