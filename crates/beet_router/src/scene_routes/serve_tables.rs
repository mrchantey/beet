//! Serving a [`TableStore`] over the table wire protocol.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The greedy segment [`ServeTables`] captures the protocol path into.
const TABLE_PATH_PARAM: &str = "table_path";

/// Mounts the [`TableWire`] protocol under `prefix`, serving the
/// [`TableStore`] its [`StoreRef`] names, else the nearest self-or-ancestor
/// one, every row of every partition of it, to a [`TableWireClient`] in
/// another process. Declaring none is an error naming how
/// ([`TableStore::missing`]): a blob store is not one.
///
/// Beside [`ServeBlobs`] rather than merged with it: that route serves bytes
/// as a static host does (an `index.html` for a directory, a redirect to a
/// public url), this one serves rows exactly, every write guarded by its
/// precondition.
///
/// Signed, with no way to mount it unsigned: it carries
/// [`RequireRuntimeKey`], so it answers only a request one of the package's
/// own runtimes signed with its runtime key, ie a [`TableWireClient`] over
/// http, and refuses any other naming the fix. A visitor never reaches it;
/// their writes go through the package's routes.
///
/// A partition action (`_action`, [`TableStore::call`]) is forwarded to its
/// store's `call` behind the same signature, so a runtime holding the key
/// reaches the actions of a deployed Worker's objects from outside, and a
/// store that hosts nothing refuses it `501`.
///
/// It serves everything, exactly as stored: a row is never filtered for who
/// asks, so a thread's partitions answer with what its people edited away or
/// deleted, which only a thread's own readers leave out (`beet_thread`'s
/// `ShownPosts`).
///
/// ```html
/// <SqliteStore path="data.db">
/// 	<ServeTables prefix="tables"/>
/// </SqliteStore>
/// ```
///
/// A store declared elsewhere, ie under the stack that deploys it, is named
/// from the url space that serves it:
///
/// ```html
/// <ServeTables prefix="_tables" {StoreRef($entity:tables)}/>
/// ```
#[template]
pub fn ServeTables(
	/// The mount path the protocol is served under, eg `tables`.
	#[prop]
	prefix: String,
) -> impl Bundle {
	(
		PathPartial::new(format!("{prefix}/*{TABLE_PATH_PARAM}?")),
		ServeTablesHandler,
		RequireRuntimeKey,
		route::exchange_overload::<Request, Response, _, _>(),
	)
}

/// The handler behind [`ServeTables`]: answers the captured protocol path
/// from the [`TableStore`] its [`StoreRef`] names, else the nearest
/// self-or-ancestor one.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub(crate) async fn ServeTablesHandler(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let asker = "`<ServeTables/>`";
	let store = match cx.caller.get::<StoreRef, _>(StoreRef::store).await {
		Ok(target) => {
			TableStore::declared(&cx.caller.world(), target, asker).await?
		}
		Err(_) => TableStore::nearest(&cx.caller, asker).await?,
	};
	let path = cx
		.input
		.captures()
		.get(TABLE_PATH_PARAM)
		.map(<[SmolStr]>::to_vec)
		.unwrap_or_default();
	TableWire::serve_path(store.provider(), &path, cx.input)
		.await
		.xok()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The environment record every mount here reads its key from, apart
	/// from any other test's.
	const KEY_ENV: &str = "BEET_TEST_SERVE_TABLES_KEY";

	/// A router serving `store` at `tables`, in the runtime's package beside
	/// its runtime key when `keyed`, and the keyring the key landed.
	fn mount(
		store: impl Bundle,
		keyed: bool,
	) -> (World, Entity, Option<RuntimeKeyring>) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let key = keyed.then(|| {
			world
				.spawn((ChildOf(root), RuntimeKey::default().with_env(KEY_ENV)))
				.id()
		});
		let router = world
			.spawn((ChildOf(root), Router, store, children![
				ServeTables {
					prefix: "tables".into()
				}
				.into_snippet_bundle()
			]))
			.flush();
		let keyring = key.map(|key| {
			world.entity(key).get::<RuntimeKeyring>().unwrap().clone()
		});
		(world, router, keyring)
	}

	fn memory() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn row() -> StoredRow {
		StoredRow::new(
			"k",
			Row::from_value(value!({ "key": "k", "value": 7 })).unwrap(),
		)
		.unwrap()
	}

	/// A request to the mount as a server receives one, its authority in
	/// the `host` header.
	fn request(method: HttpMethod, path: &str) -> Request {
		Request::new(method, path).with_header_raw("host", "tables.test")
	}

	fn put() -> Request { put_at("tables") }

	/// A put of [`row`] to the mount at `prefix`.
	fn put_at(prefix: &str) -> Request {
		request(HttpMethod::Put, &format!("/{prefix}/named_rows/k")).with_body(
			value!({ "row": Value::from_serde(&row()).unwrap() })
				.to_json_string(),
		)
	}

	async fn exchange(
		world: &mut World,
		router: Entity,
		request: Request,
	) -> Response {
		world.entity_mut(router).exchange(request).await
	}

	/// The refusal `response` carries.
	async fn refusal(response: Response) -> RuntimeKeyRefusal {
		RuntimeKeyRefusal::from_response(response).await.unwrap()
	}

	/// `signed`'s signature and body on `target`'s method and url: the
	/// request changed after signing.
	async fn retarget(signed: Request, target: Request) -> Request {
		let (signed, body) = signed.into_parts();
		let (mut parts, _) = target.into_parts();
		*parts.headers_mut() = signed.headers().clone();
		Request::from_parts(parts, body.into_bytes().await.unwrap().into())
	}

	/// `signed` with its `signature-input` rewritten by `edit`.
	fn edit_input(
		mut signed: Request,
		edit: impl FnOnce(&str) -> String,
	) -> Request {
		let headers = signed.request_parts_mut().headers_mut();
		let input =
			headers.first_raw(HttpSignature::INPUT).unwrap().to_string();
		headers.remove_raw(HttpSignature::INPUT);
		headers.set_raw(HttpSignature::INPUT, edit(&input));
		signed
	}

	/// The mounted route answers the protocol below its prefix to a signed
	/// request: a put, a read, a failed precondition and a partition kept
	/// apart.
	#[beet_core::test]
	async fn serves_the_protocol() {
		let (mut world, router, keyring) = mount(memory(), true);
		let keyring = keyring.unwrap();
		let mut send = async |request: Request| {
			let signed = keyring.sign(request).await.unwrap();
			exchange(&mut world, router, signed).await
		};
		send(put()).await.status().xpect_eq(StatusCode::NO_CONTENT);
		send(request(HttpMethod::Get, "/tables/named_rows/k"))
			.await
			.json::<StoredRow>()
			.await
			.unwrap()
			.xpect_eq(row());
		send(put().with_header_raw("if-none-match", "*"))
			.await
			.status()
			.xpect_eq(StatusCode::PRECONDITION_FAILED);
		send(request(HttpMethod::Get, "/tables/@lobby/named_rows/k"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A mount names a store declared outside its url space by `StoreRef`
	/// and serves it, not the one its ancestors carry.
	#[beet_core::test]
	async fn serves_the_store_it_names() {
		let named = memory();
		let (mut world, router, keyring) = mount(memory(), true);
		let target = world.spawn(named.clone()).id();
		world.spawn((
			ChildOf(router),
			ServeTables {
				prefix: "named".into(),
			}
			.into_snippet_bundle(),
			StoreRef(target),
		));
		world.flush();
		let signed = keyring.unwrap().sign(put_at("named")).await.unwrap();
		exchange(&mut world, router, signed)
			.await
			.status()
			.xpect_eq(StatusCode::NO_CONTENT);
		named.get("named_rows", "k").await.unwrap().xpect_some();
	}

	/// Every way a request fails its signature is refused with its typed
	/// refusal, and the refused write never reaches the store.
	#[beet_core::test]
	async fn refuses_and_writes_nothing() {
		let (mut world, router, keyring) = mount(memory(), true);
		let keyring = keyring.unwrap();
		let now = Timestamp::now();
		// well past the window either side, so a slow run, whose verify reads
		// a later clock than `now`, still lands outside it
		let past_window = RuntimeKeySignature::WINDOW_SECS + 60;
		let signed = async || keyring.sign(put()).await.unwrap();
		let cases: Vec<(&str, Request, fn(&RuntimeKeyRefusal) -> bool)> = vec![
			("unsigned", put(), |refusal| {
				matches!(refusal, RuntimeKeyRefusal::Unsigned { .. })
			}),
			(
				"an unsigned partition action",
				request(HttpMethod::Post, "/tables/_action/count"),
				|refusal| matches!(refusal, RuntimeKeyRefusal::Unsigned { .. }),
			),
			(
				"created two minutes ago",
				keyring
					.sign_at(
						put(),
						Timestamp::from_secs(now.secs() - past_window),
					)
					.await
					.unwrap(),
				|refusal| matches!(refusal, RuntimeKeyRefusal::Stale { .. }),
			),
			(
				"created two minutes ahead",
				keyring
					.sign_at(
						put(),
						Timestamp::from_secs(now.secs() + past_window),
					)
					.await
					.unwrap(),
				|refusal| matches!(refusal, RuntimeKeyRefusal::Stale { .. }),
			),
			(
				"the body changed",
				{
					let mut changed = signed().await;
					changed.set_body("{}");
					changed
				},
				|refusal| {
					matches!(refusal, RuntimeKeyRefusal::DigestMismatch { .. })
				},
			),
			(
				"the path changed",
				retarget(
					signed().await,
					request(HttpMethod::Put, "/tables/named_rows/j"),
				)
				.await,
				|refusal| matches!(refusal, RuntimeKeyRefusal::Mismatch { .. }),
			),
			(
				"the method changed",
				retarget(
					signed().await,
					request(HttpMethod::Post, "/tables/named_rows/k"),
				)
				.await,
				|refusal| matches!(refusal, RuntimeKeyRefusal::Mismatch { .. }),
			),
			(
				"the query changed",
				retarget(
					signed().await,
					request(HttpMethod::Put, "/tables/named_rows/k?x=1"),
				)
				.await,
				|refusal| matches!(refusal, RuntimeKeyRefusal::Mismatch { .. }),
			),
			(
				"another tag",
				edit_input(signed().await, |input| {
					input.replace("beet-runtime-key", "another")
				}),
				|refusal| matches!(refusal, RuntimeKeyRefusal::Unsigned { .. }),
			),
			(
				"a component missing",
				edit_input(signed().await, |input| {
					input.replace("\"@query\" ", "")
				}),
				|refusal| {
					matches!(refusal, RuntimeKeyRefusal::OtherComponents { .. })
				},
			),
			(
				"a component added",
				edit_input(signed().await, |input| {
					input.replace("\"@query\" ", "\"@query\" \"content-type\" ")
				}),
				|refusal| {
					matches!(refusal, RuntimeKeyRefusal::OtherComponents { .. })
				},
			),
		];
		for (case, sent, expected) in cases {
			let response = exchange(&mut world, router, sent).await;
			response.status().xpect_eq(StatusCode::UNAUTHORIZED);
			response
				.headers()
				.contains_raw(HttpSignature::ACCEPT)
				.xpect_true();
			let refusal = refusal(response).await;
			if !expected(&refusal) {
				panic!("{case}: refused with {refusal:?}");
			}
			let read = keyring
				.sign(request(HttpMethod::Get, "/tables/named_rows/k"))
				.await
				.unwrap();
			exchange(&mut world, router, read)
				.await
				.status()
				.xpect_eq(StatusCode::NOT_FOUND);
		}
	}

	/// A key the mount's ring does not hold is refused by id, and a nonce
	/// is spent by its first use.
	#[beet_core::test]
	async fn refuses_another_key_and_a_replay() {
		let (mut world, router, keyring) = mount(memory(), true);
		let keyring = keyring.unwrap();
		let stranger = RuntimeKeyring::memory("runtime-key").unwrap();
		let response =
			exchange(&mut world, router, stranger.sign(put()).await.unwrap())
				.await;
		match refusal(response).await {
			RuntimeKeyRefusal::UnknownKey { key_id, .. } => {
				key_id.xpect_eq(stranger.key_ids().await.unwrap()[0].clone());
			}
			refusal => panic!("refused with {refusal:?}"),
		}
		let (parts, body) = keyring.sign(put()).await.unwrap().into_parts();
		let body = body.into_bytes().await.unwrap();
		let again = || Request::from_parts(parts.clone(), body.clone().into());
		exchange(&mut world, router, again())
			.await
			.status()
			.xpect_eq(StatusCode::NO_CONTENT);
		let response = exchange(&mut world, router, again()).await;
		matches!(refusal(response).await, RuntimeKeyRefusal::Replayed { .. })
			.xpect_true();
	}

	/// The conformance suite through the mount over a real socket, the
	/// client and the mount resolving one key, and a client holding another
	/// refused with its typed error.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test(timeout_ms = 120_000)]
	async fn serves_the_suite_over_http() {
		let url = HttpServer::spawn_test_world(|app, server| {
			app.add_plugins((MinimalPlugins, ServerPlugin, RouterPlugin))
				.spawn((PackageStore::root(BlobStore::temp()), children![
					RuntimeKey::default().with_env(KEY_ENV),
					(server, children![(Router, memory(), children![
						ServeTables {
							prefix: "tables".into()
						}
						.into_snippet_bundle()
					])]),
				]));
		})
		.await;
		let client = async |keyring: RuntimeKeyring| {
			TableWireClient::connect(
				TableWireTransport::http(
					format!("{url}/tables"),
					RuntimeKeyClient::new(keyring),
				)
				.unwrap(),
			)
			.await
		};
		let own = RuntimeKeyring::local(RuntimeKey::LABEL, KEY_ENV);
		table_test::run(TableStore::new(client(own).await.unwrap())).await;
		let err = client(RuntimeKeyring::memory("runtime-key").unwrap())
			.await
			.unwrap_err();
		matches!(
			err.downcast_ref::<RuntimeKeyRefusal>(),
			Some(RuntimeKeyRefusal::UnknownKey { .. })
		)
		.xpect_true();
	}

	/// A mount whose package declares no key refuses, naming the
	/// declaration to add.
	#[beet_core::test]
	async fn refuses_without_a_key_declared() {
		let (mut world, router, _) = mount(memory(), false);
		let response = exchange(&mut world, router, put()).await;
		response.status().xpect_eq(StatusCode::UNAUTHORIZED);
		match refusal(response).await {
			RuntimeKeyRefusal::NoKey { why } => {
				why.xpect_contains("declare `<RuntimeKey/>`");
			}
			refusal => panic!("refused with {refusal:?}"),
		}
	}

	/// A mount under a blob store alone is refused, naming itself and the fix,
	/// rather than serving rows out of the wrong store.
	#[beet_core::test]
	async fn a_blob_store_is_not_served() {
		let (mut world, router, keyring) =
			mount(InMemoryBlobStore::new(), true);
		let read = keyring
			.unwrap()
			.sign(request(HttpMethod::Get, "/tables/named_rows/k"))
			.await
			.unwrap();
		let response = exchange(&mut world, router, read).await;
		response.status().is_success().xpect_false();
		response
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`<ServeTables/>` needs a table store")
			.xpect_contains("<SqliteStore");
	}
}
