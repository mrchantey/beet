// What a console line says of one argument, the same from every engine.
const show = (arg) => {
	if (typeof arg === "string") return arg;
	// `JSON.stringify` yields undefined for undefined, functions and symbols and
	// throws on a BigInt, so fall back to the string form rather than an empty one
	try {
		const json = JSON.stringify(arg);
		return json === undefined ? String(arg) : json;
	} catch {
		return String(arg);
	}
};
