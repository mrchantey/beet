// One run of a page's script in the thin web runtime: the sandbox it runs in
// and the calls it is answered, before `body.js` serves an event with it. Rust
// names what it reads before it, as `ThinWebRuntime` says.

/**
 * A frame holding a sandbox, `ready` once it takes a request. A document that
 * never starts, as under a page whose policy lets it be framed by none, is a
 * full runtime's to answer for.
 */
const openSandbox = (src) => {
	const frame = document.createElement("iframe");
	frame.setAttribute("sandbox", SANDBOX);
	frame.style.display = "none";
	frame.src = src;
	const sandbox = {};
	/** Hear each line the frame posts, the sending window its credential. */
	const onmessage = ({ source, data }) =>
		source === frame.contentWindow && sandbox.hear(data);
	addEventListener("message", onmessage);
	sandbox.ready = new Promise((resolve, reject) => {
		sandbox.hear = (line) => line === READY && resolve();
		// its script ran before it loaded, a message overtaken by that at most
		frame.onload = () => setTimeout(reject, GRACE, ESCALATE);
	});
	// heard by the run it is for, if one ever comes
	sandbox.ready.catch(() => {});
	sandbox.post = (message) =>
		frame.contentWindow.postMessage(JSON.stringify(message), "*");
	// ends the worker, and hears nothing it sends meanwhile
	sandbox.close = () => {
		removeEventListener("message", onmessage);
		frame.remove();
	};
	// beside the body, whose children a runtime booting meanwhile paints
	document.documentElement.append(frame);
	return sandbox;
};

/**
 * Run a script of the page's table, `answer` replying to each call in turn.
 * Settles as the script ends, rejecting with what it threw, with the deadline
 * it passed, or with what `answer` threw, which ends it where it stands.
 */
const runScript = (sandbox, { source, timeout, console: isHeard }, answer) => {
	let deadline;
	return new Promise((resolve, reject) => {
		deadline = setTimeout(reject, timeout, new Error("script timed out"));
		const heed = async ({ event, call, stream, line, message }) => {
			if (event === "world") {
				sandbox.post({ id: call.id, ...await answer(call) });
			} else if (event === "console") {
				console[stream === "stderr" ? "error" : "log"](line);
			} else if (event === "error") reject(new Error(message));
			else resolve();
		};
		let turn = sandbox.ready.then(() => {
			sandbox.hear = (line) => {
				turn = turn.then(() => heed(JSON.parse(line))).catch(reject);
			};
			sandbox.post({
				source,
				// the one entity a call may name, a word of the page's own
				input: { target: "target" },
				world: true,
				console: isHeard,
			});
		});
		turn.catch(reject);
	}).finally(() => {
		clearTimeout(deadline);
		sandbox.close();
	});
};

/**
 * The calls of one event's scripts over the page's subjects: read from the
 * store once, at the first of them, each write kept back as `[index, path,
 * value]` and seen by the reads after it. A call only a full runtime can answer
 * ends the run, and is refused where the page `isAlone`, with none to boot.
 */
const openRun = (subjects, readTables, isAlone) => {
	const writes = [];
	let tables;
	const valueAt = async (index) => {
		// a file that does not read is never one that holds nothing
		tables ??= readTables().catch(() => {
			throw ESCALATE;
		});
		const subject = subjects[index];
		return writes.reduce(
			(value, [other, path, slot]) =>
				other === index ? change(value, subject, path, slot) : value,
			valueOf((await tables)?.[PATCHES]?.[subject.key], subject),
		);
	};
	const serve = async (script, { op, entity, component, path, value }) => {
		const [, verb] = /^(get|set|unset)_field$/.exec(op) ?? [];
		const reach = component ? script.user?.[component] : script.record;
		if (entity !== "target" || !reach || !verb) throw ESCALATE;
		const isRead = verb === "get";
		const message = isRead ? reach.read : reach.write;
		if (message) return { status: "err", message };
		// a component does more with its fields than a page shows of them
		if (component && !isRead && !reach.fields?.includes(path)) throw ESCALATE;
		const index = reach.subject;
		// a component's fields are under no scope of the page
		const field = component ? path : `${script.scope ?? ""}.${path}`;
		const held = await valueAt(index);
		if (isRead) return { status: "ok", value: toScript(read(held, field)) };
		// one no write can make ends the run here, not at its commit
		change(held, subjects[index], field, value);
		writes.push([index, field, value]);
		return { status: "ok" };
	};
	return {
		writes,
		/** Answer a call of `script`. */
		answer: (script, call) =>
			serve(script, call).catch((err) => {
				if (err !== ESCALATE || !isAlone) throw err;
				const message =
					`\`${call.op}\` needs a full runtime, and this package ships none for the browser`;
				return { status: "err", message };
			}),
	};
};
