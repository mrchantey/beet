(() => {
	// every call in flight, by id, so a reply settles exactly the promise that
	// asked for it. Nothing here is reachable from the script: the map and the
	// counter live in this closure.
	const pending = new Map();
	let next = 0;

	const call = (op) =>
		new Promise((resolve, reject) => {
			const id = next++;
			pending.set(id, { resolve, reject });
			globalThis.__world_send({ id, ...op });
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

	// an entity is an opaque string token, so `String(entity)` is what the host
	// parses back; an entity handle stringifies to the same token, so either
	// form may be passed anywhere an entity is taken. `undefined` becomes `null`
	// because JSON has no undefined.
	const id = (entity) => String(entity);
	const json = (value) => (value === undefined ? null : value);

	// read, apply, write. Composed here rather than as a host operation because
	// a JavaScript closure has no wire form: it could never cross to the host,
	// on this backend or any other. What `func` returns is the new value;
	// returning nothing keeps the argument, which is what lets a map or a list
	// be edited in place.
	const update_field = async (entity, path, func) => {
		const current = await globalThis.world.get_field(entity, path);
		const next = func(current);
		const value = next === undefined ? current : next;
		await globalThis.world.set_field(entity, path, value);
		return value;
	};

	globalThis.world = {
		get: (entity, component) =>
			call({ op: "get", entity: id(entity), component }),
		entities: (component) => call({ op: "entities", component }),
		schema: (component) => call({ op: "schema", component }),
		spawn: (components) =>
			call({ op: "spawn", components: components || {} }),
		insert: (entity, component, value) =>
			call({
				op: "insert",
				entity: id(entity),
				component,
				value: json(value),
			}),
		remove: (entity, component) =>
			call({ op: "remove", entity: id(entity), component }),
		despawn: (entity) => call({ op: "despawn", entity: id(entity) }),
		get_field: (entity, path) =>
			call({ op: "get_field", entity: id(entity), path }),
		set_field: (entity, path, value) =>
			call({
				op: "set_field",
				entity: id(entity),
				path,
				value: json(value),
			}),
		with_field: (entity, path, func) => update_field(entity, path, func),
		create_record: (entity, collection, value, key) =>
			call({
				op: "create_record",
				entity: id(entity),
				collection,
				value: json(value) || {},
				key: key || undefined,
			}),
		delete_record: (entity) =>
			call({ op: "delete_record", entity: id(entity) }),
		open_record: (entity) =>
			call({ op: "open_record", entity: id(entity) }),
		rename_record: (entity, key) =>
			call({
				op: "rename_record",
				entity: id(entity),
				key: key || undefined,
			}),
		save_record_as: (entity, key) =>
			call({
				op: "save_record_as",
				entity: id(entity),
				key: key || undefined,
			}),
		revert_record: (entity) =>
			call({ op: "revert_record", entity: id(entity) }),
		commit_record: (entity, name) =>
			call({
				op: "commit_record",
				entity: id(entity),
				name: name || undefined,
			}),
		reset_record: (entity) =>
			call({ op: "reset_record", entity: id(entity) }),
		export_record: (entity) =>
			call({ op: "export_record", entity: id(entity) }),
		share_url: (entity) => call({ op: "share_url", entity: id(entity) }),
		save_draft: (entity) =>
			call({ op: "save_draft", entity: id(entity) }),
		discard_draft: (entity) =>
			call({ op: "discard_draft", entity: id(entity) }),
		reset_space: (entity) =>
			call({ op: "reset_space", entity: id(entity) }),
		sync_space: (entity) => call({ op: "sync_space", entity: id(entity) }),
		sign_in: (entity, account) =>
			call({ op: "sign_in", entity: id(entity), account }),
		create_account: (entity, provider) =>
			call({ op: "create_account", entity: id(entity), provider }),
		sign_out: (entity) => call({ op: "sign_out", entity: id(entity) }),
		entity: (entity) => handle(entity),
	};

	// one entity's half of the `world` API, with the entity already supplied.
	// `world.entity(id)` is how a script holds onto one; an event script is
	// handed its own as `target`.
	const handle = (entity) => ({
		id: id(entity),
		toString: () => id(entity),
		get: (component) => globalThis.world.get(entity, component),
		insert: (component, value) =>
			globalThis.world.insert(entity, component, value),
		remove: (component) => globalThis.world.remove(entity, component),
		despawn: () => globalThis.world.despawn(entity),
		get_field: (path) => globalThis.world.get_field(entity, path),
		set_field: (path, value) =>
			globalThis.world.set_field(entity, path, value),
		with_field: (path, func) => update_field(entity, path, func),
		create_record: (collection, value, key) =>
			globalThis.world.create_record(entity, collection, value, key),
		delete_record: () => globalThis.world.delete_record(entity),
		open_record: () => globalThis.world.open_record(entity),
		rename_record: (key) => globalThis.world.rename_record(entity, key),
		save_record_as: (key) => globalThis.world.save_record_as(entity, key),
		revert_record: () => globalThis.world.revert_record(entity),
		commit_record: (name) => globalThis.world.commit_record(entity, name),
		reset_record: () => globalThis.world.reset_record(entity),
		export_record: () => globalThis.world.export_record(entity),
		share_url: () => globalThis.world.share_url(entity),
		save_draft: () => globalThis.world.save_draft(entity),
		discard_draft: () => globalThis.world.discard_draft(entity),
		reset_space: () => globalThis.world.reset_space(entity),
		sync_space: () => globalThis.world.sync_space(entity),
		sign_in: (account) => globalThis.world.sign_in(entity, account),
		create_account: (provider) =>
			globalThis.world.create_account(entity, provider),
		sign_out: () => globalThis.world.sign_out(entity),
	});
})();
