//! [`ServeRecords`]: a package's own records served to its visitors, every
//! read and change checked against its collection's grants.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// The package's own records and its users' that its runtime keeps, as four
/// xrpc methods at `/xrpc` ([`RecordsClient`] holds the protocol), the one way
/// a visitor's runtime reads and changes them, declared once at a router's
/// root:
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
/// [`GrantRefusal`] ([`RecordsClient::refusal`]), a change retried under one
/// token changes the record once, and a change naming a page's island
/// answers that island rendered with the record it made
/// ([`CommittedRecord`]), as a page-load counter does ([`VisitRecorder`]).
///
/// The caller is who the request proves it is ([`ProveCaller`], on each
/// method): one of the package's own runtimes by its runtime key signature, an account by the service auth
/// token its PDS signed for the call ([`ServiceAuth`]), proxying it to the
/// package's records service, the caller an in-world exchange carries in
/// its extensions, anyone else anonymous. The service is
/// `did:web:<host>#beet_records` ([`RecordsClient::service`]), its host the
/// package's homepage (`<RuntimeConfig homepage>`), whose did document it
/// serves ([`DidServices`]) so a PDS finds it; a
/// package declaring no homepage names no service and admits no account.
/// What the caller is in the package's space ([`MemberAccess`]) is read
/// only for a collection granting members or a role a verb, and answered
/// beside the record, so a page shows a control only to who holds its verb
/// ([`Records::user_holds`]). A group's is kept beside the package's tables
/// ([`SpaceMembers`]), and where it cannot be read a change granted to
/// members or a role is refused saying why, every other going on.
///
/// A user's records of a collection `kept="runtime"` are their own account's
/// alone ([`RecordsClient::SYNC_RECORDS`]): the caller proves which account it
/// is, and is answered from that account's partition of the package's
/// [`RuntimeTableStore`] and never told of another
/// ([`RuntimeRecords`]). No other record of a user's leaves their devices this
/// way.
///
/// Only a collection the package owns is served by the rest, beside its own
/// patches (`org.beet.patch`), which every visitor's runtime lays over the
/// package's scenes, read alone. A browser request from
/// another site's page is a `403` ([`SameOrigin`]), and a body longer than
/// [`Self::MAX_BODY`] a `413`.
///
/// Where the package runs from its author's source, one more method writes a
/// file of the package as their commit ([`RecordsClient::COMMIT_FILE`]),
/// so a page it served commits where its author works: answered for a caller
/// on this machine alone ([`ServeRecords::assert_author`]), and refused by
/// every other launch.
#[template]
pub fn ServeRecords() -> impl Bundle {
	children![
		(ServeRecords::method(
			&RecordsClient::GET_RECORD,
			format!(
				"Read one record, by `GET`: its value beside the account that \
				 created it, neither where there is none. {}",
				ServeRecords::ACCOUNT
			),
		), RouteParams::new::<RecordQuery>()),
		(ServeRecords::method(
			&RecordsClient::LIST_RECORDS,
			format!(
				"Read a collection's records, by `GET`, {} at a time. {}",
				RecordsClient::PAGE,
				ServeRecords::ACCOUNT
			),
		), RouteParams::new::<RecordsQuery>()),
		(ServeRecords::method(
			&RecordsClient::CHANGE_RECORD,
			format!(
				"Change one record, by `POST` with a JSON body of the verbs \
				 to make as one change, ie `{}`. A `create` holds the fields \
				 of its `value`, its key minted here where no `rkey` is \
				 given, a `set` changes those it names and leaves the rest, a `delete` takes none, and an `increment` or a \
				 `decrement` moves the counter `field` by one. It answers the \
				 record made, or none where the caller may not read it. {}",
				ServeRecords::BODY,
				ServeRecords::ACCOUNT
			),
		), RouteParams::new::<ChangeQuery>()),
		ServeRecords::method(
			&RecordsClient::SYNC_RECORDS,
			"Bring a device of the calling account's together with the \
			 account's own records here, by `POST`, as the package's runtime \
			 calls it."
				.into(),
		),
		ServeRecords::method(
			&RecordsClient::MANAGE_RUNTIME,
			"Move the calling account's own records to or from another \
			 runtime, by `POST`, as the package's runtime calls it."
				.into(),
		),
		(
			route::exchange(
				&format!(
					"{}/{}",
					RecordsClient::PATH,
					RecordsClient::COMMIT_FILE
				),
				Action::<Request, Response>::new_async(
					async move |cx: ActionContext<Request>| -> Result<Response> {
						let route = cx.caller.clone();
						ServeRecords::commit_file(&route, cx.take()).await
					},
				),
			),
			CommitFileRoute,
			RouteDescription(
				"Write a file of the package as its author's commit, by \
				 `POST`, answered on the machine running the package from \
				 its source alone."
					.into(),
			),
		),
		ServeRecords::did_services(),
	]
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

/// Marks the route a source launch commits its author's files through
/// ([`RecordsClient::COMMIT_FILE`]), so a page it serves knows to offer the
/// commit.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct CommitFileRoute;

/// What a call about one record names.
#[derive(Debug, Default, Clone, Reflect)]
struct RecordQuery {
	/// The collection, one the package keeps for everybody, ie
	/// `org.example.task`.
	collection: SmolStr,
	/// The record's key.
	rkey: SmolStr,
	/// The name given to the caller's page as it joined the server's changes,
	/// which then hears of what it reads here.
	client: Option<SmolStr>,
}

/// What a call changing one record names.
#[derive(Debug, Default, Clone, Reflect)]
struct ChangeQuery {
	/// The collection, one the package keeps for everybody, ie
	/// `org.example.task`.
	collection: SmolStr,
	/// The record's key, which a `create` may leave to be minted. One given
	/// is of the collection's kind: a TID, ie `3lf2a7kq3xc2a`, where it is
	/// keyed `tid`.
	rkey: Option<SmolStr>,
}

/// What a call listing records names.
#[derive(Debug, Default, Clone, Reflect)]
struct RecordsQuery {
	/// The collection, one the package keeps for everybody, ie
	/// `org.example.task`.
	collection: SmolStr,
	/// The `cursor` of the last answer, to read on from it.
	cursor: Option<SmolStr>,
	/// The name given to the caller's page as it joined the server's changes,
	/// which then hears of what it reads here.
	client: Option<SmolStr>,
}

impl ServeRecords {
	/// How a program calls as an account, said of each method a grant may
	/// ask that of.
	const ACCOUNT: &'static str = "Where its collection grants this to an \
		account, call it at the account's own host, as signed in there by \
		`com.atproto.server.createSession` with the account's name and an app \
		password, and with the header `atproto-proxy` naming the service \
		`#beet_records` of the did at `/.well-known/did.json`, ie \
		`did:web:example.com#beet_records`.";
	/// A change's body, as an example.
	const BODY: &'static str =
		r#"{"ops": [{"verb": "set", "value": {"done": true}}]}"#;
	/// The longest change body read.
	pub const MAX_BODY: usize = 16 * 1024;
	/// The type the did document names the records service by.
	pub const SERVICE_TYPE: &'static str = "BeetRecords";

	/// The route answering one of the records' methods, its help saying what
	/// it `does`.
	fn method(method: &Nsid, does: String) -> impl Bundle {
		(
			RouteDescription(does.into()),
			route::exchange(
				&format!("{}/{method}", RecordsClient::PATH),
				Action::<Request, Response>::new_async(
					async move |cx: ActionContext<Request>| -> Result<Response> {
						let route = cx.caller.clone();
						ServeRecords::respond(&route, cx.take())
							.await
							.xmap(HttpError::answer_xrpc)
							.await
							.xok()
					},
				),
			),
			RecordsRoute,
			ProveCaller,
		)
	}

	/// The host of the package's homepage, its records service's did
	/// `did:web:<host>`, `None` where it declares none.
	#[cfg(feature = "atproto")]
	pub(crate) async fn host(route: &AsyncEntity) -> Result<Option<SmolStr>> {
		Self::homepage(route)
			.await
			.and_then(|homepage| homepage.authority().map(SmolStr::from))
			.xok()
	}

	/// The package's homepage, `None` where it declares none.
	#[cfg(feature = "atproto")]
	async fn homepage(route: &AsyncEntity) -> Option<Url> {
		route
			.world()
			.with(|world: &mut World| {
				world
					.get_resource::<RuntimeConfig>()
					.and_then(|config| config.homepage.clone())
			})
			.await
	}

	/// The package's records service, `did:web:<host>` naming it at the
	/// homepage so an account's PDS proxies a call to it, none where the
	/// package declares no homepage or the build proves no account.
	fn did_services() -> impl Bundle {
		cfg_if! {
			if #[cfg(feature = "atproto")] {
				DidServices::new(async |route| {
					Self::homepage(&route)
						.await
						.map(|homepage| {
							ServedDid::new(&homepage.to_string(), [(
								RecordsClient::SERVICE,
								Self::SERVICE_TYPE,
							)])
						})
						.transpose()
				})
			}
		}
	}

	/// Write the file a [`FileCommit`] names as its author's commit, as a
	/// commit in this launch writes it: a new file refused where one is
	/// held, else a write into the file held. Refused unless the package
	/// runs here from its author's source and the caller is its author
	/// ([`assert_author`](Self::assert_author)).
	async fn commit_file(
		route: &AsyncEntity,
		request: Request,
	) -> Result<Response> {
		SameOrigin::check(request.parts())?;
		if *request.method() != HttpMethod::Post {
			return Err(HttpError::new(
				StatusCode::METHOD_NOT_ALLOWED,
				format!("`{}` is called by POST", RecordsClient::COMMIT_FILE),
			)
			.into());
		}
		Self::assert_author(&request)?;
		let (_, body) = request.into_parts();
		let commit: FileCommit = MediaType::Json
			.deserialize(&body.into_bytes_within(Self::MAX_BODY).await?)
			.map_err(|err| {
				HttpError::bad_request(format!("commit body: {err}"))
			})?;
		let FileCommit {
			path,
			document,
			create,
		} = commit;
		if path.extension() != Some("json") {
			return Err(HttpError::bad_request(format!(
				"`{path}` is no json document a commit writes"
			))
			.into());
		}
		let blob = route
			.with_state::<(LinkedPackageQuery, PackageFilesQuery), _>({
				let path = path.clone();
				move |entity, (linked, files)| -> Result<Blob> {
					if !linked
						.get(entity)
						.is_ok_and(|linked| linked.is_source_launch())
					{
						return Err(HttpError::new(
							StatusCode::NOT_FOUND,
							"the package runs here from no source of its \
							 author's, so commits no file",
						)
						.into());
					}
					files.resolve(entity, &DocPath::from(path))
				}
			})
			.await??;
		SeedFile::write(&blob, &document, create).await?;
		CacheHeaders::never(Response::ok()).xok()
	}

	/// Refuse `request` unless its caller is the package's author on this
	/// machine ([`SameOrigin::is_from_this_machine`]), the page's own origin
	/// checked beside.
	///
	/// ## Errors
	/// Errors with a `403` where they are not.
	pub fn assert_author(request: &Request) -> Result {
		match SameOrigin::is_from_this_machine(request) {
			true => OK,
			false => Err(HttpError::new(
				StatusCode::FORBIDDEN,
				"a file is committed by its author on the machine running its \
				 package from source, and this request came from elsewhere or \
				 its `Host` is no name of this machine",
			)
			.into()),
		}
	}

	/// Answer `request`, a call of one of the records' methods.
	async fn respond(
		route: &AsyncEntity,
		request: Request,
	) -> Result<Response> {
		SameOrigin::check(request.parts())?;
		let method = request
			.url()
			.path()
			.last()
			.map(|method| Nsid::parse(method))
			.transpose()?
			.ok_or_else(|| HttpError::bad_request("names no xrpc method"))?;
		if [RecordsClient::SYNC_RECORDS, RecordsClient::MANAGE_RUNTIME]
			.contains(&method)
		{
			return Self::runtime(route, &method, request).await;
		}
		let param = |name: &str| request.params().get(name).map(SmolStr::from);
		let collection = param("collection")
			.ok_or_else(|| {
				HttpError::bad_request(format!(
					"`{method}` names its `collection`"
				))
			})?
			.xmap(|collection| {
				Nsid::parse(&collection).map_err(|_| {
					HttpError::bad_request(format!(
						"`{collection}` names no collection, ie \
						 `org.example.task`"
					))
				})
			})?;
		let key_param = |name: &str| {
			param(name)
				.map(|key| {
					Rkey::parse(&key).map_err(|_| {
						HttpError::bad_request(format!(
							"the `{name}` `{key}` is no record's key"
						))
					})
				})
				.transpose()
		};
		let key = key_param("rkey")?;
		let cursor = key_param("cursor")?;
		let expected = match method {
			ref method if *method == RecordsClient::CHANGE_RECORD => {
				HttpMethod::Post
			}
			_ => HttpMethod::Get,
		};
		if *request.method() != expected {
			return Err(HttpError::new(
				StatusCode::METHOD_NOT_ALLOWED,
				format!("`{method}` is called by {expected}"),
			)
			.into());
		}
		if collection == PatchRecord::COLLECTION {
			return Self::patches(route, &method, &request, key.as_ref())
				.await?
				.xmap(CacheHeaders::never)
				.xok();
		}
		let caller = ProveCaller::of(&request);
		let package = PackageCollections::of(route).await?;
		let decl = package
			.collections
			.get(&collection)
			.filter(|decl| decl.is_package_kept())
			.ok_or_else(|| {
				HttpError::new(
					StatusCode::NOT_FOUND,
					format!("the package serves no collection `{collection}`"),
				)
			})?;
		let space = CallerAccessResolver::space(route).await?;
		// whoever labels what was taken down reads it, so their role counts
		let needs_access = decl.grants.needs_access()
			|| package
				.collections
				.labels_of(&collection)
				.is_some_and(|labels| labels.grants.needs_access());
		let access = match needs_access {
			true => CallerAccessResolver::resolve(&space, &caller).await?,
			false => CallerAccess::None,
		};
		let member = access.known().cloned();
		let records = package
			.records
			.with_space(space)
			.with_caller(caller.clone(), access);
		// ahead of the read, so no change lands between the two unheard
		#[cfg(feature = "client_io")]
		if let Some(client) = param(RecordsClient::CLIENT)
			.filter(|_| !decl.grants.reads_publicly())
		{
			let reach =
				match records.package_writer(&collection).await?.read_reach() {
					Ok(reach) => Some(Some(reach)),
					// who they are could not be read, so what they hear stands
					Err(GrantRefusal {
						kind: GrantRefusalKind::Unread { .. },
						..
					}) => None,
					Err(_) => Some(None),
				};
			// one not told of changes is still answered what it asked
			if let Some(reach) = reach {
				CollectionChanges::hear(
					route,
					client,
					caller,
					collection.clone(),
					reach,
				)
				.await
				.inspect_err(|err| {
					error!("a client will not hear of `{collection}`: {err}")
				})
				.ok();
			}
		}
		let answer = match (method, key) {
			(method, Some(key)) if method == RecordsClient::GET_RECORD => {
				records
					.package_writer(&collection)
					.await?
					.read(&key)
					.await
					.map(|record| {
						record.map(|record| Self::completed(decl, record))
					})
					.and_then(|record| {
						Response::with_json(&RecordReply { record, member })
					})
			}
			(method, _) if method == RecordsClient::LIST_RECORDS => {
				Self::page(&records, &collection, cursor.as_ref())
					.await
					.and_then(|page| {
						let records = page
							.records
							.into_iter()
							.map(|record| Self::completed(decl, record))
							.collect();
						Response::with_json(&RecordsPage {
							member,
							records,
							..page
						})
					})
			}
			(method, key) if method == RecordsClient::CHANGE_RECORD => {
				Self::change(route, &records, decl, key, member, request).await
			}
			(method, None) if method == RecordsClient::GET_RECORD => {
				return Err(HttpError::bad_request(format!(
					"`{method}` names its record's `rkey`"
				))
				.into());
			}
			(method, _) => {
				return Err(HttpError::new(
					StatusCode::NOT_FOUND,
					format!(
						"the records answer `{}`, `{}` and `{}`, each naming \
						 its record's `rkey` but a list, never `{method}`",
						RecordsClient::GET_RECORD,
						RecordsClient::LIST_RECORDS,
						RecordsClient::CHANGE_RECORD,
					),
				)
				.into());
			}
		};
		let response = match answer {
			Ok(response) => response,
			Err(err) => match GrantRefusal::of(&err) {
				Some(refusal) => RecordsClient::refusal(refusal)?,
				None => return Err(err),
			},
		};
		CacheHeaders::never(response).xok()
	}

	/// `record` as a caller reads it, each field `decl` declares holding a
	/// value: a page of the browser's own knows none of their defaults.
	fn completed(
		decl: &CollectionDecl,
		mut record: StoredRecord,
	) -> StoredRecord {
		record.value = decl.complete(record.value);
		record
	}

	/// Say that a collection changed ([`CollectionChange`]), where the tables
	/// of the package of `route` have no holder of their own to: a file's or a
	/// database's, which a terminal's page over ssh follows as any other does.
	async fn tell(route: &AsyncEntity, change: CollectionChange) -> Result {
		let route_id = route.id();
		route
			.world()
			.with(move |world: &mut World| -> Result {
				let unheld = world.with_state::<(
					PackageTableStoreQuery,
					Query<(), With<DurableObjectStore>>,
				), _>(|(tables, held)| -> Result<_> {
					tables
						.declaration(route_id)?
						.xsome()
						.filter(|tables| !held.contains(*tables))
						.xok()
				})?;
				if let Some(tables) = unheld {
					world.entity_mut(tables).trigger_target(change);
				}
				OK
			})
			.await
	}

	/// Answer `method`, one of the calling account's about its own records
	/// here: a device's brought together with them ([`RuntimeRecords::sync`]),
	/// or their move to or from another runtime ([`RuntimeRecords::manage`]).
	async fn runtime(
		route: &AsyncEntity,
		method: &Nsid,
		request: Request,
	) -> Result<Response> {
		if *request.method() != HttpMethod::Post {
			return Err(HttpError::new(
				StatusCode::METHOD_NOT_ALLOWED,
				format!("`{method}` is called by POST"),
			)
			.into());
		}
		let did = match ProveCaller::account_of(&request, method) {
			Ok(did) => did,
			Err(refusal) => return refusal.xok(),
		};
		let is_sync = *method == RecordsClient::SYNC_RECORDS;
		let asked = request
			.params()
			.get(RecordsClient::PACKAGE)
			.map(SmolStr::from);
		let (_, body) = request.into_parts();
		let body = body
			.into_bytes_within(match is_sync {
				true => RuntimeRecords::MAX_BODY,
				false => RuntimePart::MAX_BODY,
			})
			.await?;
		let package = PackageCollections::of(route).await?;
		if package.collections.runtime_kept().0.is_empty() {
			return Err(HttpError::new(
				StatusCode::NOT_FOUND,
				"the package keeps no records for an account: it declares no \
				 `<Collection kept=\"runtime\">`",
			)
			.into());
		}
		// another package's records are never brought here, nor these cleared
		// for them, by an address mistyped or since given to this one
		let key = RecordsClient::package_key(&package.package)?;
		if asked.as_deref() != Some(key.as_str()) {
			return Err(HttpError::new(
				StatusCode::NOT_FOUND,
				format!(
					"this site keeps records for the package `{}`, and was \
					 asked for those of `{}`",
					package.package,
					asked.unwrap_or_default()
				),
			)
			.into());
		}
		let id = RuntimeTableStore::partition_id(&did, &package.package)?;
		let partition = RuntimeTableStore::resolve(route)
			.await?
			.partition(id.clone())?;
		// one kept for whoever asked is held to their plan
		let host = AccountHost::of(route).await?;
		let turn = match &host {
			Some(host) => host.turn(&did, &partition, KeptWork::Call).await?,
			None => None,
		};
		let turn = match turn {
			Some(turn) => turn.count(body.len()).await?.xsome(),
			None => None,
		};
		let (tables, limit, refusal) = match (&host, &turn) {
			(_, Some(turn)) => {
				(partition, turn.records_bytes(), turn.refusal().cloned())
			}
			// one that never asked has no place, nor is one made by its call:
			// it is answered as an empty one that remembers nothing would
			(Some(host), None) => (
				TableStore::new(InMemoryTableStore::new()),
				host.terms().records_bytes(),
				HostRefusal::Unasked.xsome(),
			),
			(None, None) => (
				partition,
				RuntimeTableStore::of(route).await?.account_bytes,
				None,
			),
		};
		let records = RuntimeRecords::new(tables.clone(), &package.collections)
			.with_limit(limit)
			.with_held(refusal.clone());
		let refuse = |err: BevyError| {
			HttpError::bad_request(format!("`{method}` body: {err}"))
		};
		let mut is_bringing = false;
		let response = match is_sync {
			true => {
				let request: RuntimeSyncRequest =
					MediaType::Json.deserialize(&body).map_err(refuse)?;
				is_bringing =
					!(request.changes.is_empty() && request.lost.is_empty());
				#[cfg(feature = "background")]
				let is_changing = !request.changes.is_empty();
				let reply = records.sync(request).await?;
				#[cfg(feature = "background")]
				if (is_changing || reply.elsewhere.is_some())
					&& let Some(background) =
						ServedBackground::agreed(route, &tables, &id).await?
				{
					// kept elsewhere now, where they agree again, and not
					// asked for by a device behind this runtime's own term
					let is_left = reply
						.elsewhere
						.as_ref()
						.is_some_and(|standing| !standing.is_keeping());
					match is_left {
						true => background.stop().await?,
						false => background.ask_copy(&tables).await?,
					}
				}
				MediaType::Json.serialize(&reply)?
			}
			false => {
				let mut verb: RuntimeOp =
					MediaType::Json.deserialize(&body).map_err(refuse)?;
				if let Some(refusal) = refusal
					&& refusal.holds_back(&verb)
				{
					return Err(refusal.into());
				}
				is_bringing |= matches!(
					verb,
					RuntimeOp::Load { .. }
						| RuntimeOp::Take { .. }
						| RuntimeOp::Open { .. }
				);
				// a device moving them here reads whether they would be taken
				if verb == RuntimeOp::Describe {
					verb = RuntimeOp::Host(HostOp::Describe);
				}
				if let RuntimeOp::Host(ask) = verb {
					let host =
						Self::host_account(route, &did, &id, &records, ask)
							.await?;
					let reply = records.manage(RuntimeOp::Describe).await?;
					return Response::with_json(&RuntimeOpReply {
						host,
						..reply
					})?
					.xmap(CacheHeaders::never)
					.xok();
				}
				if let RuntimeOp::Load { part, .. } = &mut verb {
					let paths = Self::account_actions(route).await?;
					part.retain_wakes(|wake| {
						paths.contains(wake.action.trim_matches('/'))
					});
				}
				#[cfg(feature = "background")]
				if let RuntimeOp::Background(ask) = verb {
					let standing =
						ServedBackground::answer(route, &tables, &id, ask)
							.await?;
					let reply = records.manage(RuntimeOp::Describe).await?;
					return Response::with_json(&RuntimeOpReply {
						background: Some(standing),
						..reply
					})?
					.xmap(CacheHeaders::never)
					.xok();
				}
				// what a first part is laid in place of is removed with it
				#[cfg(feature = "background")]
				let is_removing = match &verb {
					RuntimeOp::Erase => true,
					RuntimeOp::Load { index: 0, .. } => {
						records.standing().await?.state != RuntimeState::Open
					}
					_ => false,
				};
				#[cfg(feature = "background")]
				if is_removing
					&& let Some(background) =
						ServedBackground::agreed(route, &tables, &id).await?
				{
					// its session there ends, which removing alone would lose
					background.stop().await?;
				}
				let reply = records.manage(verb).await?;
				#[cfg(feature = "background")]
				if !reply.standing.is_keeping()
					&& let Some(background) =
						ServedBackground::agreed(route, &tables, &id).await?
				{
					background.stop().await?;
				}
				MediaType::Json.serialize(&reply)?
			}
		};
		if let Some(turn) = turn {
			if is_bringing && turn.is_ended().await? {
				// what came as it ended has nobody to stay for
				records.forget().await?;
				return Err(HostRefusal::Unasked.into());
			}
			turn.answered(response.len()).await?;
		}
		Response::ok_body(response, MediaType::Json)
			.xmap(CacheHeaders::never)
			.xok()
	}

	/// Do what the account `did`, whose records here are `records` in the
	/// partition `id`, asks of whether this site keeps any for it. `None`
	/// where it does for anybody, what is left of an account's that moved then
	/// gone from here all the same.
	async fn host_account(
		route: &AsyncEntity,
		did: &Did,
		id: &PartitionId,
		records: &RuntimeRecords,
		ask: HostOp,
	) -> Result<Option<HostStanding>> {
		let Some(host) = AccountHost::of(route).await? else {
			if let HostOp::End { moved: Some(moved) } = ask {
				let standing = records.standing().await?;
				if matches!(standing.state, RuntimeState::Closed { .. })
					&& standing.term < moved
				{
					records.forget().await?;
				}
			}
			return None.xok();
		};
		let tables = &RuntimeTableStore::resolve(route)
			.await?
			.partition(id.clone())?;
		match ask {
			HostOp::Describe => host.standing(did, tables).await,
			HostOp::Begin { agreed, term } => {
				if host.is_end_cut_short(did).await? {
					Self::end_account(route, &host, did, id, records, true)
						.await?;
				}
				host.begin(did, tables, &agreed, term).await
			}
			HostOp::End { moved } => {
				let is_left = moved.is_some()
					&& matches!(
						records.standing().await?.state,
						RuntimeState::Closed { .. }
					);
				if !is_left && records.holds_any().await? {
					return Err(Self::still_kept());
				}
				let standing = host.standing(did, tables).await?;
				let is_asked_since = standing
					.account
					.as_ref()
					.and_then(|account| account.term)
					.is_some_and(|asked| {
						moved.is_some_and(|moved| moved <= asked)
					});
				match is_asked_since {
					// a device telling of what was before its person asked
					true => standing.xok(),
					false => {
						Self::end_account(
							route, &host, did, id, records, is_left,
						)
						.await
					}
				}
			}
		}
		.map(Some)
	}

	fn still_kept() -> BevyError {
		HttpError::new(
			StatusCode::CONFLICT,
			"this site keeps records of yours still: move them elsewhere or \
			 erase them first",
		)
		.into()
	}

	/// Keep nothing for `did` any more, whose records here are `records` in
	/// the partition `id`: what is done for it while its devices are off is
	/// over, and where `is_clearing` any record still here is gone from here
	/// and nowhere else.
	///
	/// ## Errors
	/// Errors where a record is here and not to be, one brought as this was
	/// asked among them, the account then going on as it was.
	pub(crate) async fn end_account(
		route: &AsyncEntity,
		host: &AccountHost,
		did: &Did,
		id: &PartitionId,
		records: &RuntimeRecords,
		is_clearing: bool,
	) -> Result<HostStanding> {
		let tables = RuntimeTableStore::resolve(route)
			.await?
			.partition(id.clone())?;
		let is_ended = host
			.end(did, &tables, async {
				if !is_clearing && records.holds_any().await? {
					return false.xok();
				}
				#[cfg(feature = "background")]
				if let Some(background) =
					ServedBackground::agreed(route, &tables, id).await?
				{
					background.stop().await?;
				}
				records.forget().await?;
				true.xok()
			})
			.await?;
		match is_ended {
			true => host.standing(did, &tables).await,
			false => Err(Self::still_kept()),
		}
	}

	/// The path of each action here run over an account's own records, the only
	/// ones an account brings a wake of.
	async fn account_actions(route: &AsyncEntity) -> Result<HashSet<SmolStr>> {
		route
			.with_state::<Query<(&PathPattern, &PartitionAction)>, _>(
				|_, actions| {
					actions
						.iter()
						.filter(|(_, action)| {
							**action == PartitionAction::Account
						})
						.map(|(path, _)| {
							path.to_string().trim_matches('/').into()
						})
						.collect()
				},
			)
			.await
	}

	/// The package's own patches, the layer every visitor's runtime lays
	/// over its scenes: the one at `key`, else a page after the request's
	/// cursor, read from the package's tables and never changed here, none
	/// where the package designates no tables.
	async fn patches(
		route: &AsyncEntity,
		method: &Nsid,
		request: &Request,
		key: Option<&Rkey>,
	) -> Result<Response> {
		if *method == RecordsClient::CHANGE_RECORD {
			return Err(HttpError::new(
				StatusCode::METHOD_NOT_ALLOWED,
				"the package's patches are read here and changed by its \
				 authors alone",
			)
			.into());
		}
		// a package designating no tables keeps no patches, as its own
		// runtime lays none
		let designates = route
			.with_state::<PackageTableStoreQuery, _>(|entity, query| {
				query.designated(entity).is_some()
			})
			.await?;
		if !designates {
			return match key.filter(|_| *method == RecordsClient::GET_RECORD) {
				Some(_) => Response::with_json(&RecordReply {
					record: None,
					member: None,
				}),
				None => Response::with_json(&RecordsPage {
					cursor: None,
					records: Vec::new(),
					member: None,
				}),
			};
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
		match key.filter(|_| *method == RecordsClient::GET_RECORD) {
			Some(key) => store
				.get(table.as_str(), key.as_str())
				.await?
				.map(record)
				.transpose()
				.and_then(|record| {
					Response::with_json(&RecordReply {
						record,
						member: None,
					})
				}),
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
					member: None,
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
			member: None,
		}
		.xok()
	}

	/// Make the change `request` sends to `key` of `collection`, answering
	/// the record made beside what its caller is, or the island it names. A
	/// record its caller may change and not read, ie a counter anyone moves,
	/// is answered as none but to who created it just now.
	async fn change(
		route: &AsyncEntity,
		records: &Records,
		decl: &CollectionDecl,
		key: Option<Rkey>,
		member: Option<MemberAccess>,
		request: Request,
	) -> Result<Response> {
		let collection = &decl.name;
		let extensions = request.extensions.clone();
		let (parts, body) = request.into_parts();
		let change: RecordChange = MediaType::Json
			.deserialize(&body.into_bytes_within(Self::MAX_BODY).await?)
			.map_err(|err| {
				HttpError::bad_request(format!(
					"change body, ie `{}`: {err}",
					Self::BODY
				))
			})?;
		if change.island.is_some() && change.page.is_none() {
			return Err(HttpError::bad_request(
				"a change answering an island names the page holding it",
			)
			.into());
		}
		let key = match (key, change.ops.first()) {
			(Some(key), _) => key,
			(None, Some(RecordOp::Create { .. })) => decl.mint_key(),
			(None, _) => {
				return Err(HttpError::bad_request(format!(
					"`{}` names its record's `rkey`, but for a `create`",
					RecordsClient::CHANGE_RECORD
				))
				.into());
			}
		};
		let is_created =
			matches!(change.ops.first(), Some(RecordOp::Create { .. }));
		// whose it was, which goes with it
		let removed = match decl.grants.is_partly_read()
			&& change.ops.contains(&RecordOp::Delete)
		{
			true => {
				records
					.package_writer(collection)
					.await?
					.author(&key)
					.await?
			}
			false => None,
		};
		let made = records
			.change_package(collection, &key, change.ops, change.token)
			.await?;
		let is_read = match &made {
			Some(made) if !is_created => {
				records.package_writer(collection).await?.reads(made)
			}
			_ => true,
		};
		let changed = CollectionChange::new(collection.clone());
		let changed = match &made {
			Some(record) => changed.with_author(record.author.clone()),
			None => changed.with_author(removed),
		};
		Self::tell(route, changed).await?;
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
				page.extensions = extensions;
				if is_read {
					page.extensions.insert(CommittedRecord {
						id: RecordId::named(collection.clone(), key.clone()),
						value: made.map(|record| record.value),
					});
				}
				ServerIsland::respond(route, path, island, page).await
			}
			_ => Response::with_json(&RecordReply {
				record: made
					.filter(|_| is_read)
					.map(|record| Self::completed(decl, record)),
				member,
			}),
		}
	}
}

/// The package's records service as its own pages name it, a page opened on
/// this machine being served at another address than its package's homepage.
#[cfg(feature = "atproto")]
#[derive(SystemParam)]
pub(crate) struct OwnRecordsService<'w> {
	config: Option<Res<'w, RuntimeConfig>>,
	origin: Option<Res<'w, OriginRecords>>,
}

#[cfg(feature = "atproto")]
impl OwnRecordsService<'_> {
	/// The service an account's calls go to: that of wherever a page on this
	/// machine was opened, whose client is described by what it asks alone,
	/// else of the homepage, as a hosted client's metadata lists it.
	pub fn called(&self) -> Option<SmolStr> {
		self.local().or_else(|| {
			self.homepage()
				.and_then(|homepage| homepage.authority())
				.map(RecordsClient::service)
		})
	}

	/// The service its server proves an account by ([`ProveCaller`]), for a
	/// token handed to it directly: the homepage's, one on this machine being
	/// wherever its server listens rather than at the port its package was
	/// compiled with. `None` where the package declares no homepage.
	#[cfg(feature = "shell")]
	pub fn proven(&self) -> Option<SmolStr> {
		let homepage = self.homepage()?;
		self.local()
			.filter(|_| homepage.is_loopback())
			.or_else(|| homepage.authority().map(RecordsClient::service))
	}

	fn homepage(&self) -> Option<&Url> {
		self.config.as_ref()?.homepage.as_ref()
	}

	/// That of the address on this machine the page was opened from.
	fn local(&self) -> Option<SmolStr> {
		self.origin
			.as_ref()
			.filter(|records| {
				records.origin_url().is_some_and(|url| url.is_loopback())
			})
			.and_then(|records| records.service().cloned())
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

	/// A group's chat: its members post, a post removed by its author or a
	/// moderator, each counting its visits whoever loads it.
	const GROUP: &str = r#"<Router>
	<Collection name="org.beet.beetmania.message" owner="package" key="tid"
		read="anyone" create="members" delete="author, role:moderator" set="author">
		<StringField name="text"/>
		<CounterField name="visits" increment="anyone"/>
	</Collection>
	<Collection name="org.beet.beetmania.messageLabel" owner="package"
		labels="org.beet.beetmania.message"
		create="role:moderator" delete="role:moderator"/>
	<InMemoryTableStore {PackageTableStore}/>
	<ServeRecords/>
</Router>"#;

	/// A group's diaries, each page its author's to read and a moderator's,
	/// its opens counted by whoever has its address.
	const DIARY: &str = r#"<Router>
	<Collection name="org.beet.beetmania.message" owner="package" key="tid"
		read="author, role:moderator" create="signed-in" set="author"
		delete="author">
		<StringField name="text"/>
		<CounterField name="visits" increment="anyone"/>
	</Collection>
	<InMemoryTableStore {PackageTableStore}/>
	<ServeRecords/>
</Router>"#;

	/// Notes anyone keeps, listed by the entry.
	const LISTED: &str = r#"<Router>
	<Collection name="org.beet.beetmania.note" owner="package" key="tid"
		read="anyone" create="anyone" set="anyone">
		<StringField name="text"/>
	</Collection>
	<InMemoryTableStore {PackageTableStore}/>
	<ServeRecords/>
	<ul bx:for="$collection:org.beet.beetmania.note"><li>{$record:text}</li></ul>
</Router>"#;

	const NOTE: &str = "org.beet.beetmania.note";
	const TODO: &str = "org.beet.beetmania.todo";
	const MESSAGE: &str = "org.beet.beetmania.message";
	const KEY: &str = "3lf2a7kq3xc2a";

	/// A list whose package says who is in it, let in by its owner alone.
	const KEEPS_MEMBERS: &str = r#"<Router>
	<Collection name="org.beet.core.packageMember" owner="package"
		read="members" create="role:admin" delete="role:admin"/>
	<Collection name="org.beet.beetmania.todo" owner="package" key="tid"
		read="members" create="members" delete="members" set="members">
		<StringField name="title"/>
	</Collection>
	<InMemoryTableStore {PackageTableStore}/>
	<ServeRecords/>
</Router>"#;

	/// The router of [`MAIN`], and its owner's account.
	async fn site() -> (World, Entity, Caller) { site_of(MAIN).await }

	/// [`site`], its owner letting people in to its space.
	async fn team_site() -> (World, Entity, Caller) {
		let (mut world, router, owner) = site().await;
		world
			.with_state::<PackageSpaceQuery, _>(|spaces| spaces.get(router))
			.unwrap()
			.update_space(SpacePolicy::member(false))
			.await
			.unwrap();
		(world, router, owner)
	}

	/// The router of the package `entry`, and its owner's account.
	async fn site_of(entry: &str) -> (World, Entity, Caller) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router =
			test_package::load_own_files(&mut world, &[("main.bsx", entry)])
				.await;
		let owner = world.with_state::<LinkedPackageQuery, _>(|linked| {
			linked.get(router).unwrap().loader().pds().did().clone()
		});
		(world, router, Caller::Account(owner))
	}

	/// The router of a package whose account is a group, its members holding
	/// the roles given.
	async fn group(members: &[(&Caller, RoleId)]) -> (World, Entity) {
		group_of(GROUP, members).await
	}

	/// [`group`] of the package `entry`.
	async fn group_of(
		entry: &str,
		members: &[(&Caller, RoleId)],
	) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router =
			test_package::load_own_files(&mut world, &[("main.bsx", entry)])
				.await;
		let (account, name) =
			world.with_state::<LinkedPackageQuery, _>(|linked| {
				let linked = linked.get(router).unwrap();
				(
					linked.loader().pds().clone(),
					linked.package().package().name.clone(),
				)
			});
		let space = account.package_space(name.as_str()).unwrap();
		space.create_space().await.unwrap();
		space
			.update_space(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		let list = account.group_members(account.did()).unwrap();
		list.create_space().await.unwrap();
		for (caller, role) in members {
			list.put(&Rkeyed::new(
				MembershipRecord::rkey_of(caller.did().unwrap()).unwrap(),
				MembershipRecord::new(vec![RoleId::MEMBER, role.clone()]),
			))
			.await
			.unwrap();
		}
		(world, router)
	}

	/// The member of a group with no role of its own.
	fn member() -> Caller {
		Caller::Account(Did::parse("did:web:beetmaker.beet.org").unwrap())
	}

	/// The member of a group moderating its chat.
	fn moderator() -> Caller {
		Caller::Account(Did::parse("did:web:beetkeeper.beet.org").unwrap())
	}

	fn stranger() -> Caller {
		Caller::Account(Did::parse("did:web:beetlover.beet.org").unwrap())
	}

	/// A call of the records' `method` on `collection`'s record `key`, or
	/// the collection where `None`, by an unproved caller.
	fn call(method: &Nsid, collection: &str, key: Option<&str>) -> Request {
		let verb = match *method == RecordsClient::CHANGE_RECORD {
			true => HttpMethod::Post,
			false => HttpMethod::Get,
		};
		let request = Request::new(
			verb,
			format!("{}/{method}", RecordsClient::PATH).as_str(),
		)
		.with_param("collection", collection);
		match key {
			Some(key) => request.with_param("rkey", key),
			None => request,
		}
	}

	/// `request` as an in-world exchange carrying `caller`.
	fn by(caller: &Caller, mut request: Request) -> Request {
		request.extensions.insert(caller.clone());
		request
	}

	/// The record [`KEY`] of `collection`.
	fn get(collection: &str) -> Request {
		call(&RecordsClient::GET_RECORD, collection, Some(KEY))
	}

	/// The first page of `collection`.
	fn list(collection: &str) -> Request {
		call(&RecordsClient::LIST_RECORDS, collection, None)
	}

	/// `ops` sent to `collection`'s record [`KEY`].
	fn change(collection: &str, ops: Vec<RecordOp>) -> Request {
		call(&RecordsClient::CHANGE_RECORD, collection, Some(KEY))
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

	/// The refusal a `403` answered.
	async fn refusal(response: Response) -> GrantRefusal {
		RecordsClient::refusal_of(&response.text().await.unwrap()).unwrap()
	}

	/// The record a read or change answered.
	async fn record(response: Response) -> Option<StoredRecord> {
		response.json::<RecordReply>().await.unwrap().record
	}

	/// A team's list served under no account has nobody for a member, which
	/// its every refusal says with what to declare and the log once, and its
	/// owner is let in.
	#[beet_core::test]
	async fn a_team_of_no_account_says_what_to_declare() {
		let (mut world, router, owner) = site().await;
		let logged = LoggedLines::record();
		send(&mut world, router, by(&stranger(), list(TODO))).await;
		let refused =
			send(&mut world, router, by(&stranger(), list(TODO))).await;
		logged.containing("AccountRef").len().xpect_eq(1);
		refused.status().xpect_eq(StatusCode::FORBIDDEN);
		let refused = refusal(refused).await;
		let GrantRefusalKind::Unread { why, .. } = &refused.kind else {
			panic!("somebody could be a member of it: {refused}");
		};
		why.xpect_contains("AccountRef");
		send(&mut world, router, by(&owner, list(TODO)))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
	}

	/// A todo is created and read by the team's members alone, a stranger
	/// refused with who holds the verb.
	#[beet_core::test]
	async fn team_todos_are_their_members() {
		let (mut world, router, owner) = team_site().await;
		let refused = send(
			&mut world,
			router,
			by(&stranger(), change(TODO, create("title", "Sow"))),
		)
		.await;
		refused.status().xpect_eq(StatusCode::FORBIDDEN);
		refusal(refused)
			.await
			.kind
			.xpect_eq(GrantRefusalKind::NotHeld {
				holders: vec![Grantee::Members],
			});
		record(
			send(
				&mut world,
				router,
				by(&owner, change(TODO, create("title", "Sow"))),
			)
			.await,
		)
		.await
		.unwrap()
		.author
		.xpect_eq(owner.did().cloned());
		send(&mut world, router, by(&stranger(), get(TODO)))
			.await
			.status()
			.xpect_eq(StatusCode::FORBIDDEN);
		send(&mut world, router, by(&owner, list(TODO)))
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

	/// Who reads only what they wrote lists and gets that and nothing saying
	/// there is more: no other's word, author, key or count, nor a page after,
	/// however many are held. A role beside `author` reads them all.
	#[beet_core::test]
	async fn an_author_lists_their_own() {
		let (mut world, router) = group_of(DIARY, &[(
			&moderator(),
			RoleId::parse("moderator").unwrap(),
		)])
		.await;
		let write = |text: &str| {
			call(&RecordsClient::CHANGE_RECORD, MESSAGE, None)
				.with_body(
					MediaType::Json
						.serialize(&RecordChange::new(create("text", text)))
						.unwrap(),
				)
				.with_content_type(MediaType::Json)
		};
		// the stranger's pages lie among more of the member's than one page
		let mut others = Vec::new();
		for index in 0..RecordsClient::PAGE + 2 {
			let made = send(
				&mut world,
				router,
				by(&member(), write(&format!("hidden {index}"))),
			)
			.await;
			others.push(record(made).await.unwrap().key);
			if index == 0 || index == RecordsClient::PAGE {
				send(
					&mut world,
					router,
					by(&stranger(), write(&format!("own {index}"))),
				)
				.await
				.status()
				.xpect_eq(StatusCode::OK);
			}
		}
		let listed = send(&mut world, router, by(&stranger(), list(MESSAGE)))
			.await
			.text()
			.await
			.unwrap();
		listed
			.as_str()
			.xpect_contains("own 0")
			.xpect_contains("own 100");
		for hint in ["hidden", member().did().unwrap().as_str(), "cursor"] {
			listed.as_str().xnot().xpect_contains(hint);
		}
		// one held and one never there are answered alike
		let other = others.remove(0).to_string();
		let mut ask = async |key: &str| {
			let request = call(&RecordsClient::GET_RECORD, MESSAGE, Some(key));
			let response =
				send(&mut world, router, by(&stranger(), request)).await;
			(response.status(), response.text().await.unwrap())
		};
		ask(&other).await.xpect_eq(ask(KEY).await);

		send(&mut world, router, list(MESSAGE))
			.await
			.status()
			.xpect_eq(StatusCode::FORBIDDEN);
		let page = send(&mut world, router, by(&moderator(), list(MESSAGE)))
			.await
			.json::<RecordsPage>()
			.await
			.unwrap();
		page.records.len().xpect_eq(RecordsClient::PAGE);
		page.cursor.is_some().xpect_true();
	}

	/// Changing a record answers it to who may read it, and to who may not
	/// says only that it was done.
	#[beet_core::test]
	async fn a_change_answers_only_what_is_read() {
		let (mut world, router) = group_of(DIARY, &[]).await;
		let visit = || vec![RecordOp::increment("visits")];
		send(
			&mut world,
			router,
			by(&member(), change(MESSAGE, create("text", "hidden"))),
		)
		.await
		.status()
		.xpect_eq(StatusCode::OK);
		for caller in [stranger(), Caller::Anonymous] {
			let answer =
				send(&mut world, router, by(&caller, change(MESSAGE, visit())))
					.await;
			answer.status().xpect_eq(StatusCode::OK);
			answer.text().await.unwrap().xnot().xpect_contains("hidden");
		}
		record(
			send(&mut world, router, by(&member(), change(MESSAGE, visit())))
				.await,
		)
		.await
		.unwrap()
		.value
		.xpect_eq(value!({ "text": "hidden", "visits": 3 }));
	}

	/// What somebody creates is answered to them, though they read none of the
	/// collection it is in.
	#[beet_core::test]
	async fn a_create_is_answered_to_who_made_it() {
		let suggestions = DIARY
			.replace("author, role:moderator", "role:moderator")
			.replace(r#"create="signed-in""#, r#"create="anyone""#);
		let (mut world, router) = group_of(&suggestions, &[]).await;
		record(
			send(&mut world, router, change(MESSAGE, create("text", "Sow")))
				.await,
		)
		.await
		.unwrap()
		.value["text"]
			.clone()
			.xpect_eq(Value::str("Sow"));
	}

	/// Tables nobody holds say whose record changed, one removed too, so its
	/// author's other pages hear of it.
	#[beet_core::test]
	async fn a_change_says_whose_it_was() {
		let (mut world, router) = group_of(DIARY, &[]).await;
		let told = Store::<Vec<BTreeSet<Option<Did>>>>::default();
		world.add_observer(move |ev: On<CollectionChange>| {
			told.push(ev.event().authors.clone());
		});
		for ops in [create("text", "Sow"), vec![RecordOp::Delete]] {
			send(&mut world, router, by(&member(), change(MESSAGE, ops)))
				.await
				.status()
				.xpect_eq(StatusCode::OK);
		}
		told.get()
			.xpect_eq(vec![BTreeSet::from([member().did().cloned()]); 2]);
	}

	/// A create naming no key is given one of the collection's kind, each
	/// after the last.
	#[beet_core::test]
	async fn a_create_is_given_its_key() {
		let (mut world, router, owner) = site().await;
		let mut keys = Vec::new();
		for title in ["Sow", "Water"] {
			let request = call(&RecordsClient::CHANGE_RECORD, TODO, None)
				.with_json_body(&value!({
					"ops": [{ "verb": "create", "value": { "title": title } }],
				}))
				.unwrap();
			let made =
				record(send(&mut world, router, by(&owner, request)).await)
					.await
					.unwrap();
			Tid::parse(made.key.as_str()).unwrap();
			keys.push(made.key);
		}
		(keys[0] < keys[1]).xpect_true();
	}

	/// REGRESSION: under `--watch` an edit of the entry stood it up at a fresh
	/// root its declarations were not found by, so every record it kept was
	/// refused until a restart.
	#[beet_core::test]
	async fn an_edited_entry_keeps_its_records() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root =
			test_package::load_own_files(&mut world, &[("main.bsx", LISTED)])
				.await;
		let edited = LISTED.replace("<li>", "<li>a note, ");
		test_package::edit(&mut world, root, "main.bsx", &edited).await;
		let fresh =
			world.query_filtered_once::<Entity, With<PackageStore>>()[0];
		fresh.xpect_not_eq(root);
		send(&mut world, fresh, change(NOTE, create("text", "Sow")))
			.await
			.xmap(record)
			.await
			.unwrap()
			.value
			.xpect_eq(value!({ "text": "Sow" }));
	}

	/// REGRESSION: somebody at a terminal over ssh saw nothing of what a
	/// visitor added or changed in a browser until they connected again.
	#[beet_core::test]
	async fn an_open_list_follows_a_visitors_change() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router =
			test_package::load_own_files(&mut world, &[("main.bsx", LISTED)])
				.await;
		AsyncRunner::settle_async_tasks(&mut world).await;
		let shown = |world: &mut World| {
			world
				.query_filtered_once::<&Record, With<RecordRow>>()
				.into_iter()
				.map(|record| record.value["text"].clone())
				.collect::<Vec<_>>()
		};
		shown(&mut world).xpect_empty();
		for (ops, text) in [
			(create("text", "Sow"), "Sow"),
			(set("text", "Reap"), "Reap"),
		] {
			send(&mut world, router, change(NOTE, ops)).await;
			AsyncRunner::settle_async_tasks(&mut world).await;
			shown(&mut world).xpect_eq(vec![Value::str(text)]);
		}
	}

	/// A call at fault is answered `4xx` and what to send instead, and the
	/// help of each method names the params it reads.
	#[beet_core::test]
	async fn a_mistaken_call_is_told_why() {
		let (mut world, router, owner) = site().await;
		let bodied = |request: Request, body: &str| {
			by(
				&owner,
				request
					.with_body(body.as_bytes().to_vec())
					.with_content_type(MediaType::Json),
			)
		};
		let keyless = call(&RecordsClient::CHANGE_RECORD, TODO, None);
		let keyed = call(&RecordsClient::CHANGE_RECORD, TODO, Some(KEY));
		for (request, why) in [
			(by(&owner, list("todo")), "names no collection"),
			(
				bodied(keyless, ServeRecords::BODY),
				"names its record's `rkey`",
			),
			(bodied(keyed, r#"{"title": "Sow"}"#), ServeRecords::BODY),
			(
				by(
					&owner,
					change(TODO, vec![RecordOp::Create {
						value: value!({ "title": 3 }),
					}]),
				),
				"title",
			),
		] {
			let response = send(&mut world, router, request).await;
			response.status().xpect_eq(StatusCode::BAD_REQUEST);
			response
				.into_error()
				.await
				.from_xrpc()
				.message
				.xpect_contains(why);
		}
		let params = &RouteTree::of(&world, router)
			.unwrap()
			.find(&[
				RecordsClient::PATH.trim_start_matches('/'),
				RecordsClient::CHANGE_RECORD.as_str(),
			])
			.unwrap()
			.params;
		for name in ["collection", "rkey"] {
			params.declares_flag(name).xpect_true();
		}
	}

	/// A message is edited by its author alone, read by anyone, and the
	/// package's own process holds every verb.
	#[beet_core::test]
	async fn chat_is_edited_by_its_author() {
		let (mut world, router, owner) = site().await;
		for (caller, ops, status) in [
			(
				Caller::Anonymous,
				create("text", "hi"),
				StatusCode::FORBIDDEN,
			),
			(stranger(), create("text", "hi"), StatusCode::OK),
			(owner, set("text", "bye"), StatusCode::FORBIDDEN),
			(stranger(), set("text", "hello"), StatusCode::OK),
			(Caller::Package, set("text", "moderated"), StatusCode::OK),
		] {
			send(&mut world, router, by(&caller, change(MESSAGE, ops)))
				.await
				.status()
				.xpect_eq(status);
		}
		let read = record(
			send(&mut world, router, by(&Caller::Anonymous, get(MESSAGE)))
				.await,
		)
		.await
		.unwrap();
		read.value.xpect_eq(value!({ "text": "moderated" }));
		read.author.xpect_eq(stranger().did().cloned());
	}

	/// A group's moderator removes another's message and a member may not,
	/// refused by the role's name, each answered what it is there.
	#[beet_core::test]
	async fn a_group_grants_by_role() {
		let (mut world, router) = group(&[
			(&member(), RoleId::MEMBER),
			(&moderator(), RoleId::parse("moderator").unwrap()),
		])
		.await;
		// who is in no way of the group may not post
		refusal(
			send(
				&mut world,
				router,
				by(&stranger(), change(MESSAGE, create("text", "hi"))),
			)
			.await,
		)
		.await
		.kind
		.xpect_eq(GrantRefusalKind::NotHeld {
			holders: vec![Grantee::Members],
		});
		let posted = send(
			&mut world,
			router,
			by(&moderator(), change(MESSAGE, create("text", "hi"))),
		)
		.await
		.json::<RecordReply>()
		.await
		.unwrap()
		.member
		.unwrap();
		posted
			.holds(&RoleId::parse("moderator").unwrap())
			.xpect_true();
		posted.read.xpect_true();
		refusal(
			send(
				&mut world,
				router,
				by(&member(), change(MESSAGE, vec![RecordOp::Delete])),
			)
			.await,
		)
		.await
		.to_string()
		.xpect_contains("the role `moderator`");
		send(
			&mut world,
			router,
			by(&moderator(), change(MESSAGE, vec![RecordOp::Delete])),
		)
		.await
		.status()
		.xpect_eq(StatusCode::OK);
	}

	/// Where the group's host is out of reach a change granted to its
	/// members is refused saying why, and a visit still counts.
	#[cfg(feature = "atproto")]
	#[beet_core::test]
	async fn a_group_out_of_reach_refuses_its_members_alone() {
		let (mut world, router) = group(&[(&member(), RoleId::MEMBER)]).await;
		let create = |caller| by(caller, change(MESSAGE, create("text", "hi")));
		send(&mut world, router, create(&Caller::Package))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		// the account the server is signed in as answers nothing
		world.entity_mut(router).insert(Pds::new(
			XrpcPds::new(Did::parse("did:web:unreachable.example").unwrap())
				.with_endpoint("http://127.0.0.1:1"),
		));
		let refused = send(&mut world, router, create(&member())).await;
		refused.status().xpect_eq(StatusCode::FORBIDDEN);
		let refused = refusal(refused).await;
		let GrantRefusalKind::Unread { holders, why } = &refused.kind else {
			panic!("the group was read: {refused}");
		};
		holders.clone().xpect_eq(vec![Grantee::Members]);
		why.is_empty().xpect_false();
		record(
			send(
				&mut world,
				router,
				by(
					&member(),
					change(MESSAGE, vec![RecordOp::increment("visits")]),
				),
			)
			.await,
		)
		.await
		.unwrap()
		.value["visits"]
			.clone()
			.xpect_eq(value!(1));
	}

	/// A package keeping the list of its members lets in whom its owner adds
	/// there, with no group and no space made, and nobody it took out from the
	/// very next call. Somebody in it lets in nobody.
	#[beet_core::test]
	async fn a_package_lets_in_whom_it_lists() {
		let member_of = |did: &Caller| {
			PackageMember::key_of(did.did().unwrap())
				.unwrap()
				.to_string()
		};
		let (mut world, router, owner) = site_of(KEEPS_MEMBERS).await;
		let mut listed = async |caller: &Caller, op, whom: &Caller| {
			let request = call(
				&RecordsClient::CHANGE_RECORD,
				PackageMember::COLLECTION.as_str(),
				Some(&member_of(whom)),
			)
			.with_body(
				MediaType::Json
					.serialize(&RecordChange::new(vec![op]))
					.unwrap(),
			)
			.with_content_type(MediaType::Json);
			let status =
				send(&mut world, router, by(caller, request)).await.status();
			let read =
				send(&mut world, router, by(&member(), list(TODO))).await;
			(status, read.status())
		};
		let add = || RecordOp::Create {
			value: value!({ "name": "bea.example" }),
		};
		listed(&member(), add(), &member())
			.await
			.xpect_eq((StatusCode::FORBIDDEN, StatusCode::FORBIDDEN));
		listed(&owner, add(), &member())
			.await
			.xpect_eq((StatusCode::OK, StatusCode::OK));
		listed(&member(), add(), &stranger())
			.await
			.xpect_eq((StatusCode::FORBIDDEN, StatusCode::OK));
		listed(&owner, RecordOp::Delete, &member())
			.await
			.xpect_eq((StatusCode::OK, StatusCode::FORBIDDEN));
	}

	/// A member's change to a group collection granted to `members` is answered
	/// from the cached reading until [`SpaceMembers::BOUND`], the stored record
	/// stamping its author, so a change still lands after the membership record
	/// is deleted until the reading is read again. The records surface serves no
	/// membership verb, so a non-member is refused and nobody admits themselves
	/// through it.
	#[beet_core::test]
	async fn a_group_change_holds_until_the_bound() {
		let author = member();
		let (mut world, router) = group(&[(&author, RoleId::MEMBER)]).await;

		// `create` is granted to `members`; posting while in caches the member
		// reading the server checks
		let posting = |rkey: &Rkey, text: &str| {
			call(&RecordsClient::CHANGE_RECORD, MESSAGE, Some(rkey.as_str()))
				.with_body(
					MediaType::Json
						.serialize(&RecordChange::new(create("text", text)))
						.unwrap(),
				)
				.with_content_type(MediaType::Json)
		};
		let first = Rkey::parse(KEY).unwrap();
		record(
			send(&mut world, router, by(&author, posting(&first, "while in")))
				.await,
		)
		.await
		.unwrap()
		.author
		.clone()
		.xpect_eq(author.did().cloned());

		// the membership record is deleted, exactly as `beet members/remove`
		// does ([`GroupRoster::remove`] deletes the record)
		let account = world.with_state::<LinkedPackageQuery, _>(|linked| {
			linked.get(router).unwrap().loader().pds().clone()
		});
		let roster = account.group_members(account.did()).unwrap();
		roster
			.delete_record(
				&MembershipRecord::COLLECTION,
				&MembershipRecord::rkey_of(author.did().unwrap()).unwrap(),
			)
			.await
			.unwrap();

		// within the cached window the change still lands, the stored record
		// stamped with its author and the deletion nowhere in it
		let second = Rkey::from(Tid::now());
		let after =
			send(&mut world, router, by(&author, posting(&second, "after")))
				.await;
		after.status().xpect_eq(StatusCode::OK);
		record(after)
			.await
			.unwrap()
			.author
			.xpect_eq(author.did().cloned());

		// no membership verb is served here, and a non-member is refused, so
		// nobody admits themselves through the records surface
		let third = Rkey::from(Tid::now());
		refusal(
			send(&mut world, router, by(&stranger(), posting(&third, "x")))
				.await,
		)
		.await
		.kind
		.xpect_eq(GrantRefusalKind::NotHeld {
			holders: vec![Grantee::Members],
		});
	}

	/// A collection of the user's is never served, nor an undeclared one,
	/// nor a method of another's name or verb.
	#[beet_core::test]
	async fn serves_the_package_collections_alone() {
		let (mut world, router, owner) = site().await;
		for path in ["org.beet.beetmania.draft", "org.beet.beetmania.nothing"] {
			send(&mut world, router, by(&owner, list(path)))
				.await
				.status()
				.xpect_eq(StatusCode::NOT_FOUND);
		}
		send(
			&mut world,
			router,
			by(&owner, get(MESSAGE).with_method(HttpMethod::Post)),
		)
		.await
		.status()
		.xpect_eq(StatusCode::METHOD_NOT_ALLOWED);
		send(
			&mut world,
			router,
			by(&owner, Request::get("/xrpc/org.beet.records.getRecord")),
		)
		.await
		.status()
		.xpect_eq(StatusCode::BAD_REQUEST);
	}

	/// A message is taken down by a label its moderators alone write: gone for
	/// everyone but them and its author, each told what it is labeled and
	/// never by whom, and back as the label goes.
	#[beet_core::test]
	async fn a_moderator_labels_a_message() {
		const LABEL: &str = "org.beet.beetmania.messageLabel";
		let author = member();
		let (mut world, router) = group(&[
			(&author, RoleId::MEMBER),
			(&moderator(), RoleId::parse("moderator").unwrap()),
		])
		.await;
		send(
			&mut world,
			router,
			by(&author, change(MESSAGE, create("text", "buy my beets"))),
		)
		.await
		.into_result()
		.await
		.unwrap();
		let label =
			LabelRow::new(Rkey::parse(KEY).unwrap(), LabelValue::TAKEDOWN);
		let label_key = LabelRow::key_of(&label.subject).unwrap();
		let labeling = |ops: Vec<RecordOp>| {
			call(
				&RecordsClient::CHANGE_RECORD,
				LABEL,
				Some(label_key.as_str()),
			)
			.with_body(
				MediaType::Json.serialize(&RecordChange::new(ops)).unwrap(),
			)
			.with_content_type(MediaType::Json)
		};
		let take_down = || {
			labeling(vec![RecordOp::Create {
				value: Value::from_serde(&label).unwrap(),
			}])
		};
		refusal(send(&mut world, router, by(&author, take_down())).await)
			.await
			.kind
			.xpect_eq(GrantRefusalKind::NotHeld {
				holders: vec![Grantee::Role(
					RoleId::parse("moderator").unwrap(),
				)],
			});
		send(&mut world, router, by(&moderator(), take_down()))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		let shown = async |world: &mut World, caller: &Caller| {
			let read =
				record(send(world, router, by(caller, get(MESSAGE))).await)
					.await
					.map(|record| record.labels);
			let listed = send(world, router, by(caller, list(MESSAGE)))
				.await
				.json::<RecordsPage>()
				.await
				.unwrap()
				.records;
			listed
				.first()
				.map(|record| record.labels.clone())
				.xpect_eq(read.clone());
			read
		};
		for caller in [Caller::Anonymous, stranger()] {
			shown(&mut world, &caller).await.xpect_none();
		}
		for caller in [&author, &moderator()] {
			shown(&mut world, caller)
				.await
				.xpect_eq(Some(vec![LabelValue::TAKEDOWN]));
		}
		send(&mut world, router, by(&author, list(LABEL)))
			.await
			.json::<RecordsPage>()
			.await
			.unwrap()
			.records
			.first()
			.map(|record| record.author.clone())
			.xpect_eq(Some(None));
		send(
			&mut world,
			router,
			by(&moderator(), labeling(vec![RecordOp::Delete])),
		)
		.await
		.status()
		.xpect_eq(StatusCode::OK);
		shown(&mut world, &Caller::Anonymous)
			.await
			.xpect_eq(Some(Vec::new()));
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
					labels: Vec::new(),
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
			by(&Caller::Anonymous, list(&collection)),
		)
		.await
		.json::<RecordsPage>()
		.await
		.unwrap()
		.records
		.into_iter()
		.map(|record| record.value)
		.collect::<Vec<_>>()
		.xpect_eq(vec![patch.clone()]);
		record(
			send(&mut world, router, by(&Caller::Anonymous, get(&collection)))
				.await,
		)
		.await
		.unwrap()
		.value
		.xpect_eq(patch);
		send(
			&mut world,
			router,
			by(&owner, change(&collection, set("hue", "300"))),
		)
		.await
		.status()
		.xpect_eq(StatusCode::METHOD_NOT_ALLOWED);
	}

	/// A package designating no tables keeps no patches, so its layer is
	/// served empty rather than refused.
	#[beet_core::test]
	async fn a_package_without_tables_serves_no_patches() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = test_package::load_own_files(&mut world, &[(
			"main.bsx",
			"<Router><ServeRecords/></Router>",
		)])
		.await;
		let collection = PatchRecord::COLLECTION.to_string();
		send(
			&mut world,
			router,
			by(&Caller::Anonymous, list(&collection)),
		)
		.await
		.json::<RecordsPage>()
		.await
		.unwrap()
		.records
		.xpect_empty();
		record(
			send(&mut world, router, by(&Caller::Anonymous, get(&collection)))
				.await,
		)
		.await
		.xpect_none();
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
				// a signed-in visitor, as their account's service auth proves
				let client =
					RecordsClient::new("records:test", move |request| {
						let request = by(&stranger(), request);
						let router = router.clone();
						Box::pin(
							async move { router.exchange(request).await.xok() },
						)
					});
				let records =
					Records::user(TableStore::new(InMemoryTableStore::new()))
						.with_collections(&collections)
						.with_package_client(client)
						.with_caller(stranger(), default());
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

	/// A native runtime holding none of its package's runtime keys is a
	/// visitor's, its package layer its origin's records route, never the
	/// tables its declaration attaches.
	#[beet_core::test]
	async fn a_native_visitor_reads_through_the_route() {
		let (mut world, router, _) = site().await;
		send(
			&mut world,
			router,
			by(&stranger(), change(MESSAGE, create("text", "hi"))),
		)
		.await
		.into_result()
		.await
		.unwrap();
		// the same package opened by a runtime without its key
		let mut visitor = (AsyncPlugin, RouterPlugin).into_world();
		let page =
			test_package::load_own_files(&mut visitor, &[("main.bsx", MAIN)])
				.await;
		// its keyring refusing, as one opened from a published package lands
		let key = visitor.spawn((ChildOf(page), RuntimeKey::default())).id();
		visitor.entity_mut(key).insert(RuntimeKeyring::refusing(
			RuntimeKey::LABEL,
			"a visitor's runtime",
		));
		world
			.run_async_local_then(async move |world| {
				let router = world.entity(router);
				visitor.insert_resource(OriginRecords::new(
					RecordsClient::new("records:origin", move |request| {
						let router = router.clone();
						Box::pin(
							async move { router.exchange(request).await.xok() },
						)
					}),
				));
				let records = visitor
					.with_state::<(RecordsQuery, LinkedPackageQuery), _>(
						|(query, linked)| {
							let collections = linked
								.get(page)
								.unwrap()
								.package()
								.body()
								.try_get::<Collections>()
								.unwrap()
								.unwrap();
							query
								.of(page)
								.unwrap()
								.with_collections(&collections)
						},
					);
				let id =
					RecordId::named(Nsid::parse(MESSAGE)?, Rkey::parse(KEY)?);
				records
					.get(&id, value!({ "text": "" }))
					.await?
					.xpect_eq(value!({ "text": "hi" }));
				// anonymous, so refused what only the signed in may do
				GrantRefusal::of(
					&records
						.put(&id, value!({ "text": "bye" }))
						.await
						.unwrap_err(),
				)
				.unwrap()
				.verb
				.xpect_eq(RecordVerb::Set);
				OK
			})
			.await
			.unwrap();
	}

	/// A commit of `path` to the source launch, `create` a new file, from a
	/// client at `peer` addressing it as `host`.
	fn commit(path: &str, create: bool, peer: [u8; 4], host: &str) -> Request {
		let commit = FileCommit {
			path: FwdPath::new(path).unwrap(),
			document: SeedDocument::new(
				ValueSchema::document(fwd_path!("design/Note.bsx")),
				value!({ "text": "hi" }),
			),
			create,
		};
		let request = Request::post(
			format!("{}/{}", RecordsClient::PATH, RecordsClient::COMMIT_FILE)
				.as_str(),
		)
		.with_header_raw("host", host)
		.with_body(MediaType::Json.serialize(&commit).unwrap())
		.with_content_type(MediaType::Json);
		PeerAddr(StreamAddr::from(core::net::SocketAddr::from((peer, 5000))))
			.stamp(request)
	}

	/// A source launch writes a file its author commits from a page it
	/// served, a new one refused where one is held, and refuses a caller
	/// elsewhere, a proxied one and one naming another host, so a tunnel or
	/// a rebound name commits nothing.
	#[beet_core::test]
	async fn commits_a_file_for_its_author_alone() {
		let (mut world, router, _) = site().await;
		let path = "design/note/hello.json";
		for refused in [
			commit(path, true, [203, 0, 113, 7], "localhost:8337"),
			commit(path, true, [127, 0, 0, 1], "evil.example:8337"),
			commit(path, true, [127, 0, 0, 1], "localhost:8337")
				.with_header_raw("x-forwarded-for", "203.0.113.7"),
		] {
			send(&mut world, router, refused)
				.await
				.status()
				.xpect_eq(StatusCode::FORBIDDEN);
		}
		send(
			&mut world,
			router,
			commit(path, true, [127, 0, 0, 1], "localhost:8337"),
		)
		.await
		.status()
		.xpect_eq(StatusCode::OK);
		let blob = world
			.with_state::<PackageFilesQuery, _>(|files| {
				files.resolve(
					router,
					&DocPath::from(fwd_path!("design/note/hello.json")),
				)
			})
			.unwrap();
		blob.get()
			.await
			.unwrap()
			.xmap(|bytes| String::from_utf8(bytes.to_vec()).unwrap())
			.xpect_contains(r#""hi""#);
		send(
			&mut world,
			router,
			commit(path, true, [127, 0, 0, 1], "127.0.0.1:8337"),
		)
		.await
		.status()
		.xpect_eq(StatusCode::CONFLICT);
		send(
			&mut world,
			router,
			commit(
				"design/note/absent.json",
				false,
				[127, 0, 0, 1],
				"[::1]:8337",
			),
		)
		.await
		.status()
		.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A signed site's accounts, each calling by its PDS's service auth,
	/// their documents answered by a directory served from a socket, so
	/// native alone.
	#[cfg(all(feature = "atproto", not(target_arch = "wasm32")))]
	mod service_auth {
		use super::*;

		/// The homepage a signed site declares, its records service
		/// `did:web:beetmania.beet.org#beet_records`.
		const HOMEPAGE: &str = "https://beetmania.beet.org";

		/// An account with its `#atproto` key, its document answered by a
		/// [`directory`].
		struct Account {
			did: Did,
			key: Es256Key,
		}

		impl Account {
			fn new(did: &str) -> Self {
				Self {
					did: Did::parse(did).unwrap(),
					key: Es256Key::generate().unwrap(),
				}
			}

			/// The token its PDS signs for a call of `lxm` at `aud`, issued at
			/// `now`.
			fn token_at(
				&self,
				aud: &str,
				lxm: &Nsid,
				now: Timestamp,
			) -> String {
				ServiceAuth::new(self.did.clone(), aud, lxm.clone(), now)
					.sign(&self.key)
					.unwrap()
			}

			/// The token for a call of `lxm` at the site's records service.
			fn token(&self, lxm: &Nsid) -> String {
				self.token_at(&service(), lxm, Timestamp::now())
			}

			/// `request` as the PDS proxying it sends it, its token for the
			/// method `request` calls.
			fn call(&self, request: Request) -> Request {
				let lxm =
					Nsid::parse(request.url().path().last().unwrap()).unwrap();
				bearer(request, &self.token(&lxm))
			}
		}

		fn service() -> SmolStr {
			RecordsClient::service(
				Url::parse(HOMEPAGE).unwrap().authority().unwrap(),
			)
		}

		fn bearer(request: Request, token: &str) -> Request {
			request.with_header_raw("authorization", &format!("Bearer {token}"))
		}

		/// A plc directory answering each of `accounts`' documents, its url.
		async fn directory(accounts: &[&Account]) -> String {
			let documents = accounts
				.iter()
				.map(|account| {
					let did = account.did.to_string();
					let document = value!({
						"id": (did.as_str()),
						"verificationMethod": [{
							"id": (format!("{did}#atproto")),
							"type": "Multikey",
							"controller": (did.as_str()),
							"publicKeyMultibase": (DidKey::of(&account.key).multibase()),
						}],
					});
					(format!("/{did}"), document)
				})
				.collect::<HashMap<_, _>>();
			HttpServer::spawn_test(exchange_ext::handler_async(
				move |request: Request| {
					let path = format!("/{}", request.url().path().join("/"));
					let answer = match documents.get(&path) {
						Some(document) => {
							Response::with_json(document).unwrap()
						}
						None => Response::from_status(StatusCode::NOT_FOUND),
					};
					async move { answer }
				},
			))
			.await
		}

		/// The site declaring its homepage, resolving accounts through a
		/// directory of `accounts`.
		async fn signed_site(accounts: &[&Account]) -> (World, Entity) {
			let (mut world, router, _) = team_site().await;
			world.insert_resource(DidResolver {
				plc_directory: directory(accounts).await.into(),
			});
			world.resource_mut::<RuntimeConfig>().homepage =
				Some(Url::parse(HOMEPAGE).unwrap());
			(world, router)
		}

		/// Over http an account is the caller its service auth proves, as its
		/// PDS proxies the call: a chat message is created and edited by its
		/// author alone, and a todo refused to an account outside the team.
		#[beet_core::test(timeout_ms = 30_000)]
		async fn an_account_calls_by_its_service_auth() {
			let alice = Account::new("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa");
			let bob = Account::new("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb");
			let (mut world, router) = signed_site(&[&alice, &bob]).await;
			for (account, ops, status) in [
				(&alice, create("text", "hi"), StatusCode::OK),
				(&bob, set("text", "mine"), StatusCode::FORBIDDEN),
				(&alice, set("text", "hello"), StatusCode::OK),
			] {
				send(&mut world, router, account.call(change(MESSAGE, ops)))
					.await
					.status()
					.xpect_eq(status);
			}
			let read = record(send(&mut world, router, get(MESSAGE)).await)
				.await
				.unwrap();
			read.value.xpect_eq(value!({ "text": "hello" }));
			read.author.xpect_eq(Some(alice.did.clone()));
			refusal(
				send(
					&mut world,
					router,
					bob.call(change(TODO, create("title", "Sow"))),
				)
				.await,
			)
			.await
			.kind
			.xpect_eq(GrantRefusalKind::NotHeld {
				holders: vec![Grantee::Members],
			});
		}

		/// A token forged, expired, for another service or another method, or
		/// none at all, is a `401`, nothing changed; so is any token where the
		/// package declares no homepage.
		#[beet_core::test(timeout_ms = 30_000)]
		async fn refuses_every_other_token() {
			let alice = Account::new("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa");
			let mallory = Account::new("did:plc:cccccccccccccccccccccccc");
			let (mut world, router) = signed_site(&[&alice]).await;
			let lxm = &RecordsClient::CHANGE_RECORD;
			let forged = Account {
				did: alice.did.clone(),
				key: mallory.key,
			};
			let expired =
				Timestamp::from_secs(Timestamp::now().secs() - 10 * 60);
			for token in [
				forged.token(lxm),
				alice.token_at(&service(), lxm, expired),
				alice.token_at(
					"did:web:another.org#beet_records",
					lxm,
					Timestamp::now(),
				),
				alice.token(&RecordsClient::GET_RECORD),
				"not.a.token".to_string(),
			] {
				send(
					&mut world,
					router,
					bearer(change(MESSAGE, create("text", "hi")), &token),
				)
				.await
				.xmap(|response| {
					response.status().xpect_eq(StatusCode::UNAUTHORIZED);
					response.into_error()
				})
				.await
				.from_xrpc()
				.message
				// told to a stranger, so never where in the source
				.xnot()
				.xpect_contains(".rs:");
			}
			world.resource_mut::<RuntimeConfig>().homepage = None;
			send(
				&mut world,
				router,
				alice.call(change(MESSAGE, create("text", "hi"))),
			)
			.await
			.status()
			.xpect_eq(StatusCode::UNAUTHORIZED);
			record(send(&mut world, router, get(MESSAGE)).await)
				.await
				.xpect_none();
		}

		/// The records service's did document names the site's homepage, so
		/// an account's PDS finds where to proxy a call, and whatever else is
		/// served at that address with it.
		#[beet_core::test]
		async fn serves_its_service_document() {
			let (mut world, router) = signed_site(&[]).await;
			let records = value!({
				"id": "#beet_records",
				"type": "BeetRecords",
				"serviceEndpoint": "https://beetmania.beet.org",
			});
			let document = |services: Vec<Value>| {
				value!({
					"@context": ["https://www.w3.org/ns/did/v1"],
					"id": "did:web:beetmania.beet.org",
					"service": (Value::List(services)),
				})
			};
			let get = || Request::get(DidServices::PATH);
			send(&mut world, router, get())
				.await
				.json::<Value>()
				.await
				.unwrap()
				.xpect_eq(document(vec![records.clone()]));
			// a PDS beside it
			world.spawn((
				ChildOf(router),
				DidServices::new(async |_| {
					ServedDid::new(HOMEPAGE, [(
						"atproto_pds",
						"AtprotoPersonalDataServer",
					)])?
					.xsome()
					.xok()
				}),
			));
			world.flush();
			let pds = value!({
				"id": "#atproto_pds",
				"type": "AtprotoPersonalDataServer",
				"serviceEndpoint": "https://beetmania.beet.org",
			});
			send(&mut world, router, get())
				.await
				.json::<Value>()
				.await
				.unwrap()
				.xpect_eq(document(vec![records, pds]));
		}
	}
}
