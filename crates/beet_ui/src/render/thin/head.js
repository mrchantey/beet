// The thin web runtime's head half, after `value.js` and in the page itself:
// shows the page's bindings as this browser's user last left them, before
// anything paints. It reads the page's table and the paint replica and nothing
// else, so whatever it gets wrong the body half puts right from the store.
//
// It leaves the page to the body half as `page` on the pre-boot global.

const { store, subjects, bindings } = JSON.parse(
	document.querySelector(`script[type="${TABLE}"]`).textContent,
);

/** The `localStorage` item holding a copy of a subject's row. */
const replicaOf = ({ key }) => `${REPLICA}${store.database}/${PATCHES}/${key}`;

/** The text of that item, `null` where there is none to read. */
const replicated = (subject) => {
	try {
		return localStorage.getItem(replicaOf(subject));
	} catch {
		return null;
	}
};

/** Each subject's value as the page shows it, by its index. */
const values = subjects.map((subject) => {
	try {
		return valueOf(JSON.parse(replicated(subject)), subject);
	} catch {
		return subject.default;
	}
});

/**
 * Each text node and attribute a binding is shown in, by its path and name.
 * `parts` are the bindings in it: the several texts of one node, or the one
 * value of an attribute.
 */
const places = new Map();
for (const { node: path, slot, ...part } of bindings) {
	const { name, classes } = slot.attribute ?? {};
	const key = `${path} ${name}`;
	if (!places.has(key)) places.set(key, { path, name, classes, parts: [] });
	places.get(key).parts.push({ ...part, offset: slot.text?.offset });
}

/** The node at a path of the table, `undefined` where the page has none yet. */
const nodeAt = (path) => {
	const [root, ...steps] = path.split("/");
	return steps.reduce(
		(node, step) => node?.childNodes[step],
		root === "html" ? document.documentElement : document[root],
	);
};

/** Whether the parser is done with a node, so a text is all there. */
const isPast = (node) =>
	document.readyState !== "loading" ||
	(node && (node.nextSibling !== null || isPast(node.parentNode)));

/** What stands around each value in a text, `undefined` where one is not there. */
const aroundOf = (parts, text) => {
	const around = [];
	let end = 0;
	for (const { offset, served } of parts) {
		if (!text.startsWith(served, offset)) return;
		around.push(text.slice(end, offset));
		end = offset + served.length;
	}
	return [...around, text.slice(end)];
};

/**
 * Find a place in the page and check it holds what the table says was served
 * there: false where it does not, or does not yet.
 */
const settle = (place) => {
	if (place.node) return true;
	const node = nodeAt(place.path);
	if (place.name) {
		const text = node?.getAttribute?.(place.name);
		if (text === undefined || (text ?? "") !== place.parts[0].served) return false;
	} else {
		if (node?.nodeType !== Node.TEXT_NODE || !isPast(node)) return false;
		place.around = aroundOf(place.parts, node.data);
		if (!place.around) return false;
	}
	place.node = node;
	return true;
};

/** The words a value adds to a `class`, which only texts do. */
const wordsOf = (value) =>
	[value].flat()
		.filter((word) => typeof word === "string")
		.flatMap((word) => word.split(/\s+/));

/** Show `held`, the values a settled place's parts have now, in its node. */
const write = ({ node, name, classes, around }, held) => {
	if (!name) {
		node.data = held.reduce(
			(text, value, i) => text + shown(value) + around[i + 1],
			around[0],
		);
	} else if (name === "class") {
		const all = new Set([...classes, ...wordsOf(held[0])].filter(Boolean).sort());
		if (all.size) node.setAttribute(name, [...all].join(" "));
		else node.removeAttribute(name);
	} else {
		// a null is an attribute with no value
		node.setAttribute(name, held[0] === null ? "" : shown(held[0]));
	}
};

/** Show every value that changed, and whether every place is found. */
const project = () => {
	const heldIn = ({ parts }, valueAt) =>
		parts.map(({ subject, field }) => read(valueAt(subject), field) ?? null);
	let isSettled = true;
	for (const place of places.values()) {
		if (!settle(place)) {
			isSettled = false;
			continue;
		}
		const held = heldIn(place, (index) => values[index]);
		const text = JSON.stringify(held);
		place.held ??= JSON.stringify(
			heldIn(place, (index) => subjects[index].default),
		);
		if (text === place.held) continue;
		place.held = text;
		write(place, held);
	}
	return isSettled;
};

// each node is shown as the parser moves past it, before the page paints it
if (!project()) {
	const observer = new MutationObserver(() => project() && observer.disconnect());
	observer.observe(document, { childList: true, subtree: true });
	addEventListener("DOMContentLoaded", () => observer.disconnect());
}

globalThis[GLOBAL].page = {
	subjects,
	store,
	/** Show the values the store holds, false where a place is not found. */
	show(held) {
		values.splice(0, values.length, ...held);
		return project();
	},
	replicaOf,
	replicated,
	valueOf,
};
