// The thin web runtime's head half, after `value.js` and in the page itself:
// shows the page's bindings as this browser's user last left them, before
// anything paints. It reads the page's table and the paint replica and nothing
// else, so whatever it gets wrong the body half puts right from the store. The
// replica names its own items, `partitionOf` and `itemOf` (`PaintReplica`).
//
// It leaves the page to the body half as `page` on the pre-boot global.

const table = JSON.parse(
	document.querySelector(`script[type="${TABLE}"]`).textContent,
);
const { store, subjects, bindings } = table;

/** The replica's copy of a row, `undefined` where it holds none. */
const copyOf = (...row) => {
	try {
		return JSON.parse(localStorage.getItem(itemOf(...row)));
	} catch {
		// refused, or no row: the page as served until the store is read
	}
};

/**
 * Each subject's value as the page shows it, by its index: what the user set
 * of it here, over what they set everywhere, which only a component's has.
 */
const values = subjects.map(({ default: base, home, key }) =>
	merge(
		merge(base, copyOf(HOME, home, SELF) ?? {}),
		copyOf(store.database, PATCHES, key)?.set ?? {},
	)
);

/**
 * Each text node and attribute a binding is shown in, by its path and name.
 * `parts` are the bindings in it: the several texts of one node, or the one
 * value of an attribute.
 */
const places = Object.values(Object.groupBy(
	bindings,
	({ node, slot }) => `${node} ${slot.attribute?.name}`,
)).map((parts) => ({ path: parts[0].node, ...parts[0].slot.attribute, parts }));

/** The node at a path of the table, `undefined` where the page has none yet. */
const nodeAt = (path) => {
	const [root, ...steps] = path.split("/");
	return steps.reduce(
		(node, step) => node?.childNodes[step],
		document.querySelector(root),
	);
};

/** Whether the parser is done with a node, so a text is all there. */
const isPast = (node) =>
	document.readyState !== "loading" ||
	(node && (node.nextSibling !== null || isPast(node.parentNode)));

/**
 * Find a place in the page and check it holds what the table says was served
 * there: false where it does not, or does not yet.
 */
const settle = (place) => {
	if (place.node) return place.node.isConnected;
	const { path, name, parts } = place;
	const node = nodeAt(path);
	if (!node?.[name ? "attributes" : "data"] || !(name || isPast(node))) return false;
	const text = name ? node.getAttribute(name) ?? "" : node.data;
	if (
		!parts.every(({ slot, served }) =>
			name ? text === served : text.startsWith(served, slot.text.offset)
		)
	) return false;
	place.text = place.served = text;
	return place.node = node;
};

/** What a place's node reads where its parts hold `held`. */
const textOf = ({ name, classes = [], parts, served }, held) => {
	if (!name) {
		// from the last, so an offset still counts what was served
		return parts.reduceRight(
			(text, { slot, served }, i) =>
				text.slice(0, slot.text.offset) + shown(held[i]) +
				text.slice(slot.text.offset + served.length),
			served,
		);
	}
	// a null is an attribute with no value
	if (name !== "class") return shown(held[0] ?? "");
	// only a text adds to a class, by its words
	const words = [...classes, ...held.flat().filter((word) => typeof word === "string")];
	return [...new Set(words.join(" ").split(/\s+/).sort())].join(" ").trim();
};

/** Show every value that changed, and whether every place is found. */
const project = () =>
	places.map((place) => {
		if (!settle(place)) return false;
		const { node, name, address, parts } = place;
		const text = textOf(
			place,
			parts.map(({ subject, field, shown: names }) => {
				const value = read(values[subject], field) ?? null;
				return names?.[shown(value)] ?? value;
			}),
		);
		if (text === place.text) return true;
		place.text = text;
		if (!name) node.data = text;
		else if (name === "class" ? !text : address && isScript(text))
			node.removeAttribute(name);
		else node.setAttribute(name, text);
		return true;
	}).every(Boolean);

// each node is shown as the parser moves past it, before the page paints it
if (!project()) {
	const observer = new MutationObserver(() => project() && observer.disconnect());
	observer.observe(document, { childList: true, subtree: true });
	// a last text is all there once the parser stops, which changes no node
	addEventListener("DOMContentLoaded", () => {
		project();
		observer.disconnect();
	});
}

globalThis[GLOBAL].page = {
	table,
	/** Show the values the store holds, by index, false where a place is not found. */
	show(held) {
		Object.assign(values, held);
		return project();
	},
	nodeAt,
	/** What the body half reads and writes values and rows by. */
	value: { isFloat, isMap, fieldOf, byPoint, steps, read, merge, partitionOf, itemOf },
};
