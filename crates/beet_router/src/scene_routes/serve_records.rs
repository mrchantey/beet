//! [`ServeRecords`]: a package's own records served to its visitors, every
//! read and change checked against its collection's grants.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// The greedy capture the records route takes a collection and a key into.
const RECORD_PATH_PARAM: &str = "record_path";

/// The package's own records at `/_records`, the one way a visitor's
/// runtime reads and changes them ([`RecordsClient`]), declared once at a
/// router's root:
///
/// ```bsx
/// <ServeRecords/>
/// ```
///
/// The package's server is each record's single writer: a change arrives as
/// the verbs it makes ([`RecordChange`]), never the record they make, and
/// each is checked against the collection's grants for the caller, made on
/// the record the package's tables hold and answered with the record made
/// ([`Records::change_package`]). A refusal is a `403` holding the
/// [`GrantRefusal`], a change retried under one `Idempotency-Key` changes
/// the record once, and a change naming a page's island answers that island
/// rendered with the record it made ([`CommittedRecord`]), as a page-load
/// counter does ([`VisitRecorder`]).
///
/// The caller is who the request proves it is: one of the package's own
/// runtimes by its runtime key signature, the caller an in-world exchange
/// carries in its extensions, anyone else anonymous. Membership of the
/// package's space is read only for a collection granting members a verb.
///
/// Only a collection the package owns is served, a user's own records
/// never leaving the user's devices this way, beside the package's own
/// patches (`org.beet.patch`), which every visitor's runtime lays over the
/// package's scenes, read alone. A browser request from
/// another site's page is a `403` ([`SameOrigin`]), and a body longer than
/// [`Self::MAX_BODY`] a `413`.
#[template]
pub fn ServeRecords() -> impl Bundle {
	(
		route::exchange(
			&format!("{}/*{RECORD_PATH_PARAM}", RecordsClient::PATH),
			Action::<Request, Response>::new_async(
				async move |cx: ActionContext<Request>| -> Result<Response> {
					let route = cx.caller.clone();
					ServeRecords::respond(&route, cx.take()).await
				},
			),
		),
		RecordsRoute,
	)
}

/// The record a change just made, carried in the [`Extensions`] of the
/// island request its route renders, so the island shows exactly that
/// record, never a later read. An extension, so no client can claim one.
#[derive(Debug, Clone, PartialEq)]
pub struct CommittedRecord {
	/// The record changed.
	pub id: RecordId,
	/// What it holds, `None` once deleted.
	pub value: Option<Value>,
}

impl CommittedRecord {
	/// The value `id` holds as the current request committed it, `None`
	/// where it committed nothing to `id`.
	pub fn of(
		stack: &RequestContextStack,
		id: &RecordId,
	) -> Option<Option<Value>> {
		stack
			.try_current()
			.and_then(|cx| cx.extensions().get::<Self>())
			.filter(|committed| &committed.id == id)
			.map(|committed| committed.value.clone())
	}
}

impl ServeRecords {
	/// The longest change body read.
	pub const MAX_BODY: usize = 16 * 1024;

	/// Answer `request`, matched from the records `route`.
	async fn respond(
		route: &AsyncEntity,
		request: Request,
	) -> Result<Response> {
		SameOrigin::check(request.parts())?;
		let segments = request
			.captures()
			.get(RECORD_PATH_PARAM)
			.map(<[SmolStr]>::to_vec)
			.unwrap_or_default();
		let (collection, key) = match segments.as_slice() {
			[collection] => (Nsid::parse(collection)?, None),
			[collection, key] => {
				(Nsid::parse(collection)?, Some(Rkey::parse(key)?))
			}
			_ => {
				return Err(HttpError::bad_request(format!(
					"{} names a collection, then optionally a record key",
					RecordsClient::PATH
				))
				.into());
			}
		};
		if collection == PatchRecord::COLLECTION {
			return Self::patches(route, &request, key.as_ref())
				.await?
				.xmap(Self::no_store)
				.xok();
		}
		let (caller, request) = match Self::caller(route, request).await? {
			Ok(proved) => proved,
			Err(refusal) => return refusal.xok(),
		};
		let package = PackageCollections::of(route).await?;
		let decl = package
			.collections
			.get(&collection)
			.filter(|decl| decl.owner == Owner::Package && decl.from.is_none())
			.ok_or_else(|| {
				HttpError::new(
					StatusCode::NOT_FOUND,
					format!("the package serves no collection `{collection}`"),
				)
			})?;
		let member = match decl.grants.names_members() {
			true => Self::member(route, &caller).await?,
			false => false,
		};
		let records = package.records.with_caller(caller, member);
		let answer = match (*request.method(), key) {
			(HttpMethod::Get, Some(key)) => records
				.package_writer(&collection)
				.await?
				.read(&key)
				.await
				.and_then(|record| Response::with_json(&record)),
			(HttpMethod::Get, None) => {
				let cursor = request
					.params()
					.get("cursor")
					.map(|cursor| Rkey::parse(cursor))
					.transpose()?;
				Self::page(&records, &collection, cursor.as_ref())
					.await
					.and_then(|page| Response::with_json(&page))
			}
			(HttpMethod::Post, Some(key)) => {
				Self::change(route, &records, &collection, &key, request).await
			}
			(method, _) => {
				return Err(HttpError::new(
					StatusCode::METHOD_NOT_ALLOWED,
					format!(
						"{} reads by GET and changes a record by POST, never \
						 {method}",
						RecordsClient::PATH
					),
				)
				.into());
			}
		};
		let response = match answer {
			Ok(response) => response,
			Err(err) => match GrantRefusal::of(&err) {
				Some(refusal) => Response::with_json(refusal)?
					.with_status(StatusCode::FORBIDDEN),
				None => return Err(err),
			},
		};
		Self::no_store(response).xok()
	}

	/// `response`, never stored by a cache, as every answer here is.
	fn no_store(mut response: Response) -> Response {
		response
			.parts
			.headers
			.set::<header::CacheControl>(CacheHeaders::no_store().value(None));
		response
	}

	/// The package's own patches, the layer every visitor's runtime lays
	/// over its scenes: the one at `key`, else a page after the request's
	/// cursor, read from the package's tables and never changed here.
	async fn patches(
		route: &AsyncEntity,
		request: &Request,
		key: Option<&Rkey>,
	) -> Result<Response> {
		if *request.method() != HttpMethod::Get {
			return Err(HttpError::new(
				StatusCode::METHOD_NOT_ALLOWED,
				"the package's patches are read here and changed by its \
				 authors alone",
			)
			.into());
		}
		let store = PackageTableStore::resolve(route).await?;
		let table = PatchRecord::COLLECTION;
		let record = |row: StoredRow| -> Result<StoredRecord> {
			let (key, _, row) = row.into_parts();
			StoredRecord::from_row(
				Rkey::parse(key.as_str())?,
				row.into_json_form(),
			)
		};
		match key {
			Some(key) => store
				.get(table.as_str(), key.as_str())
				.await?
				.map(record)
				.transpose()
				.and_then(|record| Response::with_json(&record)),
			None => {
				let cursor = request.params().get("cursor").map(SmolStr::from);
				let mut after = store
					.scan_all(table.as_str(), Scan::default())
					.await?
					.into_iter()
					.map(record)
					.collect::<Result<Vec<_>>>()?
					.into_iter()
					.filter(|record| {
						cursor.as_ref().is_none_or(|cursor| {
							record.key.as_str() > cursor.as_str()
						})
					})
					.collect::<Vec<_>>();
				let more = after.len() > RecordsClient::PAGE;
				after.truncate(RecordsClient::PAGE);
				Response::with_json(&RecordsPage {
					cursor: more
						.then(|| after.last().map(|record| record.key.clone()))
						.flatten(),
					records: after,
				})
			}
		}
	}

	/// The page of `collection`'s records after `cursor`, at most
	/// [`RecordsClient::PAGE`] of them.
	async fn page(
		records: &Records,
		collection: &Nsid,
		cursor: Option<&Rkey>,
	) -> Result<RecordsPage> {
		let all = records.package_writer(collection).await?.list().await?;
		let mut after = all
			.into_iter()
			.filter(|record| cursor.is_none_or(|cursor| record.key > *cursor))
			.collect::<Vec<_>>();
		let more = after.len() > RecordsClient::PAGE;
		after.truncate(RecordsClient::PAGE);
		RecordsPage {
			cursor: more
				.then(|| after.last().map(|record| record.key.clone()))
				.flatten(),
			records: after,
		}
		.xok()
	}

	/// Make the change `request` sends to `key` of `collection`, answering
	/// the record made or the island it names.
	async fn change(
		route: &AsyncEntity,
		records: &Records,
		collection: &Nsid,
		key: &Rkey,
		request: Request,
	) -> Result<Response> {
		let token = request
			.headers()
			.first_raw(RecordWriter::TOKEN_HEADER)
			.map(Uuid::parse_str)
			.transpose()
			.map_err(|err| {
				HttpError::bad_request(format!(
					"`{}` is no uuid: {err}",
					RecordWriter::TOKEN_HEADER
				))
			})?;
		let (parts, body) = request.into_parts();
		let change: RecordChange = MediaType::Json
			.deserialize(&body.into_bytes_within(Self::MAX_BODY).await?)
			.map_err(|err| {
				HttpError::bad_request(format!("change body: {err}"))
			})?;
		if change.island.is_some() && change.page.is_none() {
			return Err(HttpError::bad_request(
				"a change answering an island names the page holding it",
			)
			.into());
		}
		let made = records
			.change_package(collection, key, change.ops, token)
			.await?;
		match (change.page, change.island) {
			(Some(page), Some(island)) => {
				// the page's own read, carrying the record it committed
				let path = Url::coerce(page.as_str()).path().clone();
				let mut page = parts
					.with_method(HttpMethod::Get)
					.with_accept(MediaType::Html);
				*page.params_mut() = default();
				page.set_captures(default());
				page.headers_mut().remove::<header::ContentType>();
				page.headers_mut().remove::<header::ContentLength>();
				let mut page = Request::from_parts(page, default());
				page.extensions.insert(CommittedRecord {
					id: RecordId::named(collection.clone(), key.clone()),
					value: made.map(|record| record.value),
				});
				ServerIsland::respond(route, path, island, page).await
			}
			_ => Response::with_json(&made),
		}
	}

	/// Who `request` proves it is, and the request with its body buffered
	/// where a signature covered it, or the refusal of a signature that
	/// does not verify.
	async fn caller(
		route: &AsyncEntity,
		request: Request,
	) -> Result<Result<(Caller, Request), Response>> {
		if let Some(caller) = request.extensions.get::<Caller>() {
			return Ok(Ok((caller.clone(), request)));
		}
		let signed = request
			.headers()
			.first_raw(HttpSignature::INPUT)
			.is_some_and(|input| input.contains(RuntimeKeySignature::TAG));
		if !signed {
			return Ok(Ok((Caller::Anonymous, request)));
		}
		let keyring = match RuntimeKey::resolve(route).await {
			Ok(keyring) => keyring,
			Err(err) => {
				return Ok(Err(RuntimeKeyRefusal::NoKey {
					why: err.to_string().into(),
				}
				.into_response()));
			}
		};
		match keyring.verify(request).await {
			Ok(request) => Ok(Ok((Caller::Package, request))),
			Err(refusal) => Ok(Err(refusal.into_response())),
		}
	}

	/// Whether `caller` is a member of the space of `route`'s package: its
	/// owner, or an account its space lists.
	async fn member(route: &AsyncEntity, caller: &Caller) -> Result<bool> {
		let Some(did) = caller.did().cloned() else {
			return Ok(false);
		};
		let pds = route
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked
					.get(entity)
					.map(|linked| linked.loader().pds().clone())
			})
			.await??;
		if pds.did() == &did {
			return Ok(true);
		}
		if pds.scope().space_ref().is_none() {
			return Ok(false);
		}
		pds.list_members()
			.await?
			.iter()
			.any(|member| member.did == did)
			.xok()
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::launch::test_package;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// A team's todos, its members' alone; a chat anyone reads, its
	/// messages edited by their authors; and a collection of the user's.
	const MAIN: &str = r#"<Router>
	<Collection name="org.beet.beetmania.todo" owner="package" key="tid"
		read="members" create="members" delete="author" set="members">
		<StringField name="title"/>
	</Collection>
	<Collection name="org.beet.beetmania.message" owner="package" key="tid"
		read="anyone" create="signed-in" delete="author" set="author">
		<StringField name="text"/>
	</Collection>
	<Collection name="org.beet.beetmania.draft" key="tid">
		<StringField name="text"/>
	</Collection>
	<InMemoryTableStore {PackageTableStore}/>
	<ServeRecords/>
</Router>"#;

	const TODO: &str = "org.beet.beetmania.todo";
	const MESSAGE: &str = "org.beet.beetmania.message";
	const KEY: &str = "3lf2a7kq3xc2a";

	/// The package's router, and its owner's account.
	async fn site() -> (World, Entity, Caller) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router =
			test_package::load_own_files(&mut world, &[("main.bsx", MAIN)])
				.await;
		let owner = world.with_state::<LinkedPackageQuery, _>(|linked| {
			linked.get(router).unwrap().loader().pds().did().clone()
		});
		(world, router, Caller::Account(owner))
	}

	fn stranger() -> Caller {
		Caller::Account(Did::parse("did:web:beetlover.beet.org").unwrap())
	}

	/// A request to `path` below the records route, sent by `caller`.
	fn request(method: HttpMethod, path: &str, caller: &Caller) -> Request {
		let mut request = Request::new(
			method,
			format!("{}/{path}", RecordsClient::PATH).as_str(),
		);
		request.extensions.insert(caller.clone());
		request
	}

	/// `ops` sent to `collection`'s record [`KEY`] by `caller`.
	fn change(
		collection: &str,
		ops: Vec<RecordOp>,
		caller: &Caller,
	) -> Request {
		request(HttpMethod::Post, &format!("{collection}/{KEY}"), caller)
			.with_body(
				MediaType::Json.serialize(&RecordChange::new(ops)).unwrap(),
			)
			.with_content_type(MediaType::Json)
	}

	fn create(field: &str, text: &str) -> Vec<RecordOp> {
		vec![RecordOp::Create {
			value: value!({ field: text }),
		}]
	}

	fn set(field: &str, text: &str) -> Vec<RecordOp> {
		vec![RecordOp::Set {
			value: value!({ field: text }),
		}]
	}

	async fn send(
		world: &mut World,
		router: Entity,
		request: Request,
	) -> Response {
		world.entity_mut(router).exchange(request).await
	}

	/// A todo is created and read by the team's members alone, a stranger
	/// refused with who holds the verb.
	#[beet_core::test]
	async fn team_todos_are_their_members() {
		let (mut world, router, owner) = site().await;
		let refused = send(
			&mut world,
			router,
			change(TODO, create("title", "Sow"), &stranger()),
		)
		.await;
		refused.status().xpect_eq(StatusCode::FORBIDDEN);
		refused.json::<GrantRefusal>().await.unwrap().kind.xpect_eq(
			GrantRefusalKind::NotHeld {
				holders: vec![Grantee::Members],
			},
		);
		send(
			&mut world,
			router,
			change(TODO, create("title", "Sow"), &owner),
		)
		.await
		.json::<Option<StoredRecord>>()
		.await
		.unwrap()
		.unwrap()
		.author
		.xpect_eq(owner.did().cloned());
		send(
			&mut world,
			router,
			request(HttpMethod::Get, &format!("{TODO}/{KEY}"), &stranger()),
		)
		.await
		.status()
		.xpect_eq(StatusCode::FORBIDDEN);
		send(&mut world, router, request(HttpMethod::Get, TODO, &owner))
			.await
			.json::<RecordsPage>()
			.await
			.unwrap()
			.records
			.into_iter()
			.map(|record| record.value)
			.collect::<Vec<_>>()
			.xpect_eq(vec![value!({ "title": "Sow" })]);
	}

	/// A message is edited by its author alone, read by anyone, and the
	/// package's own process holds every verb.
	#[beet_core::test]
	async fn chat_is_edited_by_its_author() {
		let (mut world, router, owner) = site().await;
		send(
			&mut world,
			router,
			change(MESSAGE, create("text", "hi"), &Caller::Anonymous),
		)
		.await
		.status()
		.xpect_eq(StatusCode::FORBIDDEN);
		send(
			&mut world,
			router,
			change(MESSAGE, create("text", "hi"), &stranger()),
		)
		.await
		.into_result()
		.await
		.unwrap();
		send(
			&mut world,
			router,
			change(MESSAGE, set("text", "bye"), &owner),
		)
		.await
		.status()
		.xpect_eq(StatusCode::FORBIDDEN);
		send(
			&mut world,
			router,
			change(MESSAGE, set("text", "hello"), &stranger()),
		)
		.await
		.into_result()
		.await
		.unwrap();
		send(
			&mut world,
			router,
			change(MESSAGE, set("text", "moderated"), &Caller::Package),
		)
		.await
		.into_result()
		.await
		.unwrap();
		let read = send(
			&mut world,
			router,
			request(
				HttpMethod::Get,
				&format!("{MESSAGE}/{KEY}"),
				&Caller::Anonymous,
			),
		)
		.await
		.json::<Option<StoredRecord>>()
		.await
		.unwrap()
		.unwrap();
		read.value.xpect_eq(value!({ "text": "moderated" }));
		read.author.xpect_eq(stranger().did().cloned());
	}

	/// A collection of the user's is never served, nor an undeclared one.
	#[beet_core::test]
	async fn serves_the_package_collections_alone() {
		let (mut world, router, owner) = site().await;
		for path in ["org.beet.beetmania.draft", "org.beet.beetmania.nothing"] {
			send(&mut world, router, request(HttpMethod::Get, path, &owner))
				.await
				.status()
				.xpect_eq(StatusCode::NOT_FOUND);
		}
	}

	/// The package's own patches are served to anyone, read alone, so a
	/// visitor's runtime lays the package's layer over its scenes.
	#[beet_core::test]
	async fn serves_the_package_patches_read_only() {
		let (mut world, router, owner) = site().await;
		let patch = value!({
			"target": "main.bsx#0/org.beet.ui#theme",
			"set": { "hue": 300 }
		});
		let tables = world
			.run_async_local_then(async move |world| {
				PackageTableStore::resolve(&world.entity(router)).await
			})
			.await
			.unwrap();
		tables
			.put(
				PatchRecord::COLLECTION.as_str(),
				StoredRecord {
					key: Rkey::parse(KEY).unwrap(),
					value: patch.clone(),
					author: None,
				}
				.into_row(&PatchRecord::COLLECTION)
				.unwrap(),
				Precondition::Any,
			)
			.await
			.unwrap();
		let collection = PatchRecord::COLLECTION.to_string();
		send(
			&mut world,
			router,
			request(HttpMethod::Get, &collection, &Caller::Anonymous),
		)
		.await
		.json::<RecordsPage>()
		.await
		.unwrap()
		.records
		.into_iter()
		.map(|record| record.value)
		.collect::<Vec<_>>()
		.xpect_eq(vec![patch]);
		send(
			&mut world,
			router,
			request(HttpMethod::Post, &format!("{collection}/{KEY}"), &owner),
		)
		.await
		.status()
		.xpect_eq(StatusCode::METHOD_NOT_ALLOWED);
	}

	/// A visitor's records reach the package's through its records route
	/// ([`RecordsClient`]), reading what the package holds and changing it
	/// by the verbs each change makes, which its grants check.
	#[beet_core::test]
	async fn a_visitor_reads_and_changes_through_the_client() {
		let (mut world, router, _) = site().await;
		let collections = world.with_state::<LinkedPackageQuery, _>(|linked| {
			linked
				.get(router)
				.unwrap()
				.package()
				.body()
				.try_get::<Collections>()
				.unwrap()
				.unwrap()
		});
		world
			.run_async_local_then(async move |world| {
				let router = world.entity(router);
				// a signed-in visitor, as their origin's session proves them
				let client =
					RecordsClient::new("records:test", move |mut request| {
						request.extensions.insert(stranger());
						let router = router.clone();
						Box::pin(
							async move { router.exchange(request).await.xok() },
						)
					});
				let records =
					Records::user(TableStore::new(InMemoryTableStore::new()))
						.with_collections(&collections)
						.with_package_client(client)
						.with_caller(stranger(), false);
				let id =
					RecordId::named(Nsid::parse(MESSAGE)?, Rkey::parse(KEY)?);
				records.put(&id, value!({ "text": "hi" })).await?;
				records
					.get(&id, value!({ "text": "" }))
					.await?
					.xpect_eq(value!({ "text": "hi" }));
				records.put(&id, value!({ "text": "hello" })).await?;
				records
					.list(&Nsid::parse(MESSAGE)?)
					.await?
					.into_iter()
					.map(|(_, value)| value.unwrap())
					.collect::<Vec<_>>()
					.xpect_eq(vec![value!({ "text": "hello" })]);
				// a todo is the team's, its read refused to a stranger as
				// the server refuses it, so no change is sent
				let todo =
					RecordId::named(Nsid::parse(TODO)?, Rkey::parse(KEY)?);
				GrantRefusal::of(
					&records
						.put(&todo, value!({ "title": "Sow" }))
						.await
						.unwrap_err(),
				)
				.unwrap()
				.verb
				.xpect_eq(RecordVerb::Read);
				OK
			})
			.await
			.unwrap();
	}
}
