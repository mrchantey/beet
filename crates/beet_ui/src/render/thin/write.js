// A record's value as a thin runtime changes it, and the file it is stored in:
// the writing half, pure, the first part of the body half after `value.js`.

/** Thrown at what only a full runtime can do. */
const ESCALATE = Symbol("escalate");

/**
 * Whether JavaScript holds a value as it was written: no integer past the 53
 * bits of its number, no bytes, no float spelled another way than beet's own.
 */
const isPortable = (value) =>
	isFloat(value)
		? /^-?(0|[1-9]\d*)(\.\d*[1-9])?$/.test(value.value)
		: typeof value === "object" && value
		? !("$bytes" in value) && Object.values(value).every(isPortable)
		: typeof value !== "number" || Number.isSafeInteger(value);

/**
 * What the row of a subject's patch sets, `undefined` where there is no row.
 * A patch doing anything else, or holding what JavaScript would lose, did not
 * read, which is never the same as there being none.
 */
const setOf = (row, { target }) => {
	if (!row) return;
	if (row.target !== target || !("set" in row) || !isPortable(row.set)) {
		throw ESCALATE;
	}
	return row.set;
};

/** A subject's value under the row of its patch. */
const valueOf = (row, subject) => {
	const set = setOf(row, subject);
	return set === undefined ? subject.default : merge(subject.default, set);
};

/** A value with each it holds replaced by what `func` makes of it. */
const mapEach = (value, func) =>
	Array.isArray(value)
		? value.map(func)
		: typeof value === "object" && value
		? Object.fromEntries(
			Object.entries(value).map(([key, value]) => [key, func(value)]),
		)
		: value;

/** A value a script passed, in its wire form. */
const fromScript = (value) => {
	if (typeof value === "number" && !Number.isSafeInteger(value)) {
		const text = String(value);
		// past what a number holds, or spelled with an exponent
		if (Number.isInteger(value) || !/^-?\d+\.\d+$/.test(text)) throw ESCALATE;
		return { $type: FLOAT, value: text };
	}
	return mapEach(value ?? null, fromScript);
};

/** A value as a script reads it, a float its number. */
const toScript = (value) =>
	isFloat(value) ? +value.value : mapEach(value, toScript);

/**
 * `value` with `slot` at a path of keys, a missing or null parent made a map.
 * An element of a list is no one's to assign, nor is the whole value.
 */
const assign = (value, path, slot) => {
	const set = (value, [step, ...rest]) => {
		if (step === undefined) return slot;
		const map = value ?? {};
		if (typeof step === "number" || !isMap(map)) throw ESCALATE;
		return { ...map, [step]: set(fieldOf(map, step), rest) };
	};
	const all = steps(path);
	if (!all.length) throw ESCALATE;
	return set(value, all);
};

/**
 * `value` with nothing of the user's at a path, `base` being what is under it:
 * what `base` holds there, and where it holds nothing the key gone, with each
 * map that leaves empty.
 */
const unset = (value, base, [step, ...rest]) => {
	if (step === undefined) return base;
	if (typeof step === "number") throw ESCALATE;
	if (!isMap(value)) return value;
	const { [step]: held, ...others } = value;
	const left = unset(held, isMap(base) ? fieldOf(base, step) : undefined, rest);
	const all = left === undefined ? others : { ...others, [step]: left };
	return base === undefined && !Object.keys(all).length ? undefined : all;
};

/** A subject's value with a script's write made, `undefined` unsetting. */
const change = (value, subject, path, slot) =>
	slot === undefined
		? unset(value, subject.default, steps(path))
		: assign(value, path, fromScript(slot));

/** Whether a change at one path is a change at another, either within the other. */
const overlaps = (left, right) => {
	const [one, other] = [left, right].map((path) =>
		["", ...steps(path), ""].join(".")
	);
	return one.startsWith(other) || other.startsWith(one);
};

/** Whether two values are one. */
const isSame = (left, right) => encode(left) === encode(right);

/**
 * What `value` sets over `base`, `undefined` where they agree: each key that
 * differs, a key only `base` holds never missed.
 */
const difference = (value, base) => {
	if (!isMap(value) || !isMap(base)) {
		return isSame(value, base) ? undefined : value;
	}
	const set = Object.entries(value).flatMap(([key, value]) => {
		const changed = Object.hasOwn(base, key)
			? difference(value, base[key])
			: value;
		return changed === undefined ? [] : [[key, changed]];
	});
	return set.length ? Object.fromEntries(set) : undefined;
};

/** A value as a store writes it: two spaces a level, each map sorted. */
const encode = (value, pad = "\n") => {
	const inner = `${pad}  `;
	const block = ([open, close], items) =>
		items.length
			? open + inner + items.join(`,${inner}`) + pad + close
			: open + close;
	return Array.isArray(value)
		? block("[]", value.map((item) => encode(item, inner)))
		: typeof value === "object" && value
		? block(
			"{}",
			Object.keys(value).sort(byPoint).map((key) =>
				`${JSON.stringify(key)}: ${encode(value[key], inner)}`
			),
		)
		: JSON.stringify(value);
};

/**
 * The text of a written map with the member `name` replaced: `func` is given
 * the member's own text, `undefined` where there is none, and answers what it
 * becomes, `undefined` for nothing. Every other member keeps each byte.
 * `undefined` where no member is left.
 */
const replaceMember = (text, name, func, pad = "\n") => {
	const inner = `${pad}  `;
	const [open, close] = [`{${inner}`, `${pad}}`];
	if (text !== undefined && !(text.startsWith(open) && text.endsWith(close))) {
		throw ESCALATE;
	}
	// a string holds no newline of its own, so only a member of this map
	// starts at this depth
	const members = (text?.slice(open.length, -close.length) ?? "")
		.split(new RegExp(`,${inner}(?=")`))
		.filter(Boolean)
		.map((member) => {
			const [, key, value] = /^("(?:[^"\\]|\\.)*"): ([^]*)$/.exec(member) ?? [];
			if (!key) throw ESCALATE;
			return [JSON.parse(key), value, member];
		});
	const changed = func(members.find(([key]) => key === name)?.[1], inner);
	const kept = members.filter(([key]) => key !== name);
	if (changed !== undefined) {
		kept.push([name, , `${JSON.stringify(name)}: ${changed}`]);
		kept.sort(([left], [right]) => byPoint(left, right));
	}
	return kept.length
		? open + kept.map(([, , member]) => member).join(`,${inner}`) + close
		: undefined;
};

/**
 * The text of a store's file with one row put, or removed where `row` is
 * `undefined`: `undefined` where nothing is left of it.
 */
const putRow = (file, table, key, row) => {
	const text = replaceMember(
		file?.slice(0, -1),
		table,
		(rows, pad) =>
			replaceMember(
				rows,
				key,
				(_, pad) => (row === undefined ? undefined : encode(row, pad)),
				pad,
			),
	);
	return text && `${text}\n`;
};

/**
 * The file with a run's writes made, `changes` a list of a subject and its
 * `[path, value]` writes in the order they were made: each subject's patch is
 * what now differs from its default, unwritten where it was that already and
 * removed where that is nothing. The first write names the package the rows
 * follow.
 */
const commit = (file, upstream, written, changes) => {
	const tables = file && JSON.parse(file);
	const put = changes.reduce((text, [subject, writes]) => {
		const row = tables?.[PATCHES]?.[subject.key];
		const value = writes.reduce(
			(value, [path, slot]) => change(value, subject, path, slot),
			valueOf(row, subject),
		);
		const set = difference(value, subject.default);
		if (isSame(set, setOf(row, subject))) return text;
		return putRow(
			text,
			PATCHES,
			subject.key,
			set && {
				$type: PATCHES,
				set,
				target: subject.target,
				written,
			},
		);
	}, file);
	return put === file || !upstream || tables?.[UPSTREAM]
		? put
		: putRow(put, UPSTREAM, SELF, upstream);
};
