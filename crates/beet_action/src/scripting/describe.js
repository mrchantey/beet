// A thrown value as one message, the same from every engine. V8's `stack` opens
// with the message and QuickJS's does not, so the message is prepended unless it
// is already there.
const describe = (err) => {
	if (!(err instanceof Error)) return String(err);
	const stack = String(err.stack || "");
	return stack.startsWith(err.name) ? stack : `${err}\n${stack}`;
};
