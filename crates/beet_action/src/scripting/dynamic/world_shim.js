(() => {
	// every call in flight, by id, so a reply settles exactly the promise that
	// asked for it. Nothing here is reachable from the script: the map and the
	// counter live in this closure.
	const pending = new Map();
	let next = 0;

	const call = (op, args) =>
		new Promise((resolve, reject) => {
			const id = next++;
			pending.set(id, { resolve, reject });
			globalThis.__world_send({ id, op, ...args });
		});

	// the host's half: one reply per call, settling or rejecting it. An `err`
	// rejects with a real `Error`, so a refused write is catchable at the call
	// site rather than a silent no-op.
	globalThis.__world_reply = (reply) => {
		const settle = pending.get(reply.id);
		if (settle === undefined) return;
		pending.delete(reply.id);
		if (reply.status === "ok") settle.resolve(reply.value);
		else settle.reject(new Error(reply.message));
	};

	// how each argument crosses. An entity is an opaque string token, so
	// `String(entity)` is what the host parses back; an entity handle
	// stringifies to the same token, so either form may be passed anywhere an
	// entity is taken. `undefined` becomes `null` because JSON has no
	// undefined, and an absent name stays absent.
	const cross = {
		entity: String,
		value: (value) => (value === undefined ? null : value),
		components: (components) => components || {},
		key: (key) => key || undefined,
		name: (name) => name || undefined,
	};

	// a call of `op` by its arguments' names
	const method = (op, names) => (...args) =>
		call(
			op,
			Object.fromEntries(names.map((name, i) => [
				name,
				cross[name] ? cross[name](args[i]) : args[i],
			])),
		);

	// what one entity is the subject of, each by the names of the rest of its
	// arguments, so `world.entity(id)` and an event's `target` are never a
	// narrower API than the `world` calls they stand in for
	const subject = {
		get: ["component"],
		insert: ["component", "value"],
		remove: ["component"],
		despawn: [],
		get_field: ["path", "component"],
		set_field: ["path", "value", "component"],
		unset_field: ["path", "component"],
		create_record: ["collection", "value", "key"],
		delete_record: [],
		open_record: [],
		rename_record: ["key"],
		save_record_as: ["key"],
		revert_record: [],
		commit_record: ["name"],
		reset_record: [],
		export_record: [],
		share_url: [],
		save_draft: [],
		discard_draft: [],
		reset_space: [],
		sync_space: [],
		sign_in: ["account"],
		create_account: ["provider"],
		sign_out: [],
	};

	const world = globalThis.world = {
		entities: method("entities", ["component"]),
		schema: method("schema", ["component"]),
		spawn: method("spawn", ["components"]),
		// read, apply, write. Composed here rather than as a host operation
		// because a JavaScript closure has no wire form: it could never cross to
		// the host, on this backend or any other. What `func` returns is the new
		// value; returning nothing keeps the argument, which is what lets a map
		// or a list be edited in place.
		with_field: async (entity, path, func, component) => {
			const current = await world.get_field(entity, path, component);
			const next = func(current);
			const value = next === undefined ? current : next;
			await world.set_field(entity, path, value, component);
			return value;
		},
		// what the user set of the nearest `component`, by the verbs a record's
		// fields have: a field they set none of reads `undefined`, whatever the
		// component itself holds
		user: (entity, component) => ({
			get_field: (path) => world.get_field(entity, path, component),
			set_field: (path, value) =>
				world.set_field(entity, path, value, component),
			unset_field: (path) => world.unset_field(entity, path, component),
			with_field: (path, func) =>
				world.with_field(entity, path, func, component),
		}),
		// one entity's half of the API, with the entity already supplied: how a
		// script holds onto one
		entity: (entity) => {
			const id = String(entity);
			const handle = { id, toString: () => id };
			for (const name of [...Object.keys(subject), "with_field", "user"]) {
				handle[name] = (...args) => world[name](id, ...args);
			}
			return handle;
		},
	};
	for (const op in subject) {
		world[op] = method(op, ["entity", ...subject[op]]);
	}
	// a record created of nothing is an empty one
	const create = world.create_record;
	world.create_record = (entity, collection, value, key) =>
		create(entity, collection, value || {}, key);
})();
