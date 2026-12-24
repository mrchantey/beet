// The sandbox's worker, a script's own realm: it deletes every global QuickJS
// does not have, then runs the one request it is sent, posting an event a line
// (`ScriptEvent`) and taking a line for each `world` call it posted
// (`WorldReply`).
//
// The deletion is parity and never the wall: a script reaching for `fetch`
// fails here as it does in QuickJS. The wall is the frame's policy, which this
// realm inherits and so does any realm it could make.
(() => {
	// the names kept, QuickJS's own (`script_sandbox.rs` holds the two alike).
	// A list of what to keep, since what a worker holds beside these differs by
	// engine and grows.
	const KEEP = new Set(
		"AggregateError Array ArrayBuffer AsyncDisposableStack Atomics BigInt BigInt64Array BigUint64Array Boolean DOMException DataView Date DisposableStack Error EvalError FinalizationRegistry Float16Array Float32Array Float64Array Function Infinity Int16Array Int32Array Int8Array InternalError Iterator JSON Map Math NaN Number Object Promise Proxy RangeError ReferenceError Reflect RegExp Set SharedArrayBuffer String SuppressedError Symbol SyntaxError TypeError URIError Uint16Array Uint32Array Uint8Array Uint8ClampedArray WeakMap WeakRef WeakSet atob btoa decodeURI decodeURIComponent encodeURI encodeURIComponent escape eval globalThis isFinite isNaN parseFloat parseInt performance queueMicrotask undefined unescape".split(
			" ",
		),
	);

	const post = postMessage.bind(globalThis);
	const emit = (event) => post(JSON.stringify(event));

	const show = (arg) => {
		if (typeof arg === "string") return arg;
		// `JSON.stringify` yields undefined for undefined, functions and symbols
		// and throws on a BigInt, so fall back to the string form rather than an
		// empty one
		try {
			const json = JSON.stringify(arg);
			return json === undefined ? String(arg) : json;
		} catch {
			return String(arg);
		}
	};
	const write = (stream) => (...args) =>
		emit({ event: "console", stream, line: args.map(show).join(" ") });

	// a thrown value as one message. V8's `stack` opens with the message and
	// QuickJS's does not, so the message is prepended unless it is already
	// there, as the embedded engine's pump does
	const describe = (err) => {
		if (!(err instanceof Error)) return String(err);
		const stack = String(err.stack || "");
		return stack.startsWith(err.name) ? stack : `${err}\n${stack}`;
	};

	const run = async (request) => {
		try {
			// the console the host granted, or none at all: an ambient one left in
			// place would bypass the lines
			const [log, error] = [write("stdout"), write("stderr")];
			if (request.console) {
				globalThis.console = { log, info: log, debug: log, warn: error, error };
			} else {
				delete globalThis.console;
			}
			globalThis.input = request.input;
			// a script granted no world has none to reach for
			if (request.world) {
				globalThis.__world_send = (call) => emit({ event: "world", call });
				__WORLD_SHIM__
			}
			// indirect, so in the global scope and out of reach of what is here. The
			// source is one expression, the promise of an async function's answer
			const value = await (0, eval)(request.source);
			// one that answered nothing emits no `value`, which JSON drops
			emit({ event: "output", value });
		} catch (err) {
			emit({ event: "error", message: describe(err) });
		}
	};

	let isRunning = false;
	addEventListener("message", ({ data }) => {
		const line = JSON.parse(data);
		if (isRunning) return globalThis.__world_reply?.(line);
		isRunning = true;
		run(line);
	});

	// most of these sit on the global's prototypes, not the global
	for (
		let scope = globalThis;
		scope && scope !== Object.prototype;
		scope = Object.getPrototypeOf(scope)
	) {
		for (const name of Object.getOwnPropertyNames(scope)) {
			// an engine's constant (Chromium's `PERSISTENT`) refuses, harmlessly
			if (!KEEP.has(name)) Reflect.deleteProperty(scope, name);
		}
	}
})();
