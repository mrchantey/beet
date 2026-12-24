// the sandbox's worker, a script's own realm. It takes its channel to the
// frame, deletes every global QuickJS does not have, then runs the one program
// it is sent.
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
	let receive;
	addEventListener("message", (event) => {
		if (receive) {
			receive(event.data);
			return;
		}
		// the program takes this before the script it carries runs
		globalThis.__sandbox = {
			post,
			listen: (func) => {
				receive = func;
			},
		};
		receive = () => {};
		(0, eval)(event.data);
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
