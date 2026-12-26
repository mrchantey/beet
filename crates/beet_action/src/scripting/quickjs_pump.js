(() => {
	__DESCRIBE__

	// the embedded engine has no host realm to post to, so a call is handed
	// straight over as an encoding the pump loop on the rust side decodes.
	globalThis.__world_send = (call) =>
		globalThis.__world_send_json(JSON.stringify(call));

	// a promise's state is not observable from outside it, and the pump has to
	// know when the script is finished to stop serving. So the script's own
	// promise records how it settled, as data the host reads between pumps.
	// `JSON.stringify` drops an undefined value, which is how a script that
	// produced none reads back.
	globalThis.__world_begin = (promise) => {
		Promise.resolve(promise).then(
			(value) => {
				globalThis.__world_done = JSON.stringify({
					status: "ok",
					value,
				});
			},
			(err) => {
				globalThis.__world_done = JSON.stringify({
					status: "err",
					message: describe(err),
				});
			},
		);
	};
})();
