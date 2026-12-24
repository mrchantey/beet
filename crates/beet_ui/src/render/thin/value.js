// A record's value as a thin runtime holds it, and the text it shows as: the
// reading half, pure, the first part of the head half and shared with the body.
//
// A value is kept in its wire form throughout, `AtprotoValue`'s: a float is
// `{"$type": "org.beet.core#float", "value": "1.5"}`, since JavaScript's one
// number would forget which it was. `conformance/` holds the cases Rust and
// this file are both held to. Rust names what it reads before it, as
// `ThinWebRuntime` says.

/** Thrown at what only a full runtime can do. */
const ESCALATE = Symbol("escalate");

/** Whether a value is a float, whose text is `value.value`. */
const isFloat = (value) => value?.$type === FLOAT;

/** Whether a value is a map, so has fields of its own. */
const isMap = (value) =>
	typeof value === "object" && value && !Array.isArray(value) && !isFloat(value);

/** The field `key` of a map, never one of the prototype's. */
const fieldOf = (map, key) => (Object.hasOwn(map, key) ? map[key] : undefined);

/** Order by code point, which `<` on strings is not past U+FFFF. */
const byPoint = (left, right) => {
	const others = [...right];
	for (const [i, point] of [...left].entries()) {
		if (point === others[i]) continue;
		return point.codePointAt() - (others[i]?.codePointAt() ?? -1);
	}
	return left.length - right.length;
};

/** The text a value shows as. */
const shown = (value) =>
	Array.isArray(value)
		? `[${value.map(shown).join(", ")}]`
		: isMap(value)
		? `{${Object.keys(value).sort(byPoint).map((key) => `${key}: ${shown(value[key])}`).join(", ")}}`
		: String(isFloat(value) ? value.value : value ?? null);

/**
 * Whether JavaScript holds a value as it was written: no integer past the 53
 * bits of its number, no bytes, no float spelled another way than beet's own.
 */
const isHeld = (value) =>
	isFloat(value)
		? /^-?(0|[1-9]\d*)(\.\d*[1-9])?$/.test(value.value)
		: typeof value === "object" && value
		? !("$bytes" in value) && Object.values(value).every(isHeld)
		: typeof value !== "number" || Number.isSafeInteger(value);

/** A dotted path's segments, `[n]` an index and anything else a key. */
const steps = (path) =>
	path.split(".").filter(Boolean).map((step) => {
		const index = /^\[(\d+)\]$/.exec(step);
		return index ? +index[1] : step;
	});

/** The value at a path, `undefined` where there is none. */
const read = (value, path) =>
	steps(path).reduce(
		(value, step) =>
			typeof step === "number"
				? Array.isArray(value) ? value[step] : undefined
				: isMap(value) ? fieldOf(value, step) : undefined,
		value,
	);

/** `over` laid onto `under`: maps merged by key, anything else replaced. */
const lay = (under, over) =>
	isMap(under) && isMap(over)
		? Object.fromEntries([
			...Object.entries(under),
			...Object.entries(over).map(([key, value]) => [
				key,
				lay(fieldOf(under, key), value),
			]),
		])
		: over;

/**
 * What the row of a subject's patch sets, `undefined` where there is no row.
 * A patch doing anything else, or holding what JavaScript would lose, did not
 * read, which is never the same as there being none.
 */
const patchOf = (row, { target }) => {
	if (!row) return;
	if (row.target !== target || !("set" in row) || !isHeld(row.set)) {
		throw ESCALATE;
	}
	return row.set;
};

/** A subject's value under the row of its patch. */
const valueOf = (row, subject) => {
	const set = patchOf(row, subject);
	return set === undefined ? subject.default : lay(subject.default, set);
};
