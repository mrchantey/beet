//! [`ServeBackground`]: what a package's site serves so its runtime works for
//! its users while their devices are off.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Lets a package that says why ([`Background`]) work for a user while every
/// device of theirs is off, declared once at a router's root beside its
/// `<ServeRecords/>`:
///
/// ```bsx
/// <Background reason="Answers your guests while your phone is off"/>
/// <ServeRecords/>
/// <ServeBackground/>
/// ```
///
/// Its user is shown the reason and agrees at their own PDS, which then lists
/// this runtime among what they let in and is asked each hour whether it still
/// does ([`BackgroundAccount`]). Until then none of its actions is woken for
/// them and no vendor is answered. Taking it back, there or here, stops all of
/// it and drops every token this runtime held for them.
///
/// It serves two files' worth, both of the client it is let in as
/// ([`BackgroundClient`]): its metadata, and where the consent answers.
///
/// Once let in it also copies what an account's records became to that
/// account's own PDS within an hour of a change, as their devices do, so a
/// runtime lost while they are all off loses no more than that.
///
/// `secret` names what it seals their tokens with and makes its own key of, 32
/// random bytes ([`HostSecret`]), made where the nearest [`SecretStore`] holds
/// none: lost, every account is asked to agree again.
#[template]
pub fn ServeBackground(
	#[prop(default = SmolStr::new_static("RUNTIME_SECRET"))] secret: SmolStr,
) -> impl Bundle {
	(ServedBackground { secret }, children![
		(
			route::exchange(
				BackgroundClient::METADATA_PATH,
				Action::<Request, Response>::new_async(
					async move |cx: ActionContext<Request>| -> Result<Response> {
						ServedBackground::metadata(&cx.caller).await
					},
				),
			),
			HttpMethod::Get,
		),
		(
			route::exchange(
				BackgroundClient::CALLBACK_PATH,
				Action::<Request, Response>::new_async(
					async move |cx: ActionContext<Request>| -> Result<Response> {
						let route = cx.caller.clone();
						ServedBackground::land(&route, cx.take()).await
					},
				),
			),
			HttpMethod::Get,
		),
		route::new(BackgroundAccount::COPY, CopyAccountRecords),
	])
}

/// The package's runtime works for its users while their devices are off,
/// where they let it.
#[derive(Debug, Clone, Component)]
pub struct ServedBackground {
	/// The label of the secret it seals with.
	secret: SmolStr,
}

impl ServedBackground {
	/// How many of a vendor's customers one post of its is answered for at
	/// once.
	const ANSWERED_AT_ONCE: usize = 8;

	/// The runtime of `route`'s package as its accounts' PDSes know it, `None`
	/// where it declares nothing done while a user's devices are off.
	///
	/// ## Errors
	/// Errors where it declares two, or names no homepage.
	async fn host(
		route: &AsyncEntity,
	) -> Result<Option<(BackgroundClient, Option<TableStore>)>> {
		let declared = route
			.with_state::<(
				Query<(Entity, &Self)>,
				SecretQuery,
				Option<Res<RuntimeConfig>>,
				Option<Res<DidResolver>>,
			), _>(|_, (declared, secrets, config, resolver)| {
				let mut declared = declared.iter();
				let Some((entity, runtime)) = declared.next() else {
					return Ok(None);
				};
				if declared.next().is_some() {
					bevybail!("a runtime declares one `<ServeBackground/>`");
				}
				let config = config.as_deref();
				let homepage = config
					.and_then(|config| config.homepage.clone())
					.ok_or_else(|| {
						bevyhow!(
							"a `<ServeBackground/>` is let in by the address \
							 of its package's site, and this package names \
							 none: `<RuntimeConfig homepage>`"
						)
					})?;
				Ok(Some((
					entity,
					homepage.to_string(),
					config
						.map(|config| config.title.clone())
						.unwrap_or_default(),
					secrets.nearest(entity, &runtime.secret),
					resolver.map(|held| held.clone()).unwrap_or_default(),
				)))
			})
			.await??;
		let Some((entity, site, name, secret, resolver)) = declared else {
			return Ok(None);
		};
		// what no store holds is made there once
		let secret =
			StoredSecret::new(secret.store().clone(), secret.secret().clone());
		let host = BackgroundClient::new(
			&site,
			name,
			HostSecret::ensure(&secret).await?,
		)
		.with_resolver(resolver);
		// a package with no tables of its own answers no vendor
		let claims = PackageTableStore::resolve(&route.world().entity(entity))
			.await
			.inspect_err(|err| debug!("no vendor is answered here: {err}"))
			.ok();
		(host, claims).xsome().xok()
	}

	/// The part of the account whose partition `id` is `tables`, `None` where
	/// this runtime does nothing while its devices are off. One whose package
	/// says no more why it would still has what it was let in with to give up.
	async fn account(
		route: &AsyncEntity,
		tables: &TableStore,
		id: &PartitionId,
	) -> Result<Option<BackgroundAccount>> {
		Self::host(route)
			.await?
			.map(|(host, claims)| host.account(tables.clone(), claims, id))
			.transpose()
	}

	/// [`account`](Self::account) where it agreed to anything, so nobody who
	/// did not waits on this runtime's secret.
	pub(crate) async fn agreed(
		route: &AsyncEntity,
		tables: &TableStore,
		id: &PartitionId,
	) -> Result<Option<BackgroundAccount>> {
		match BackgroundAccount::grant_of(tables).await? {
			None => None.xok(),
			Some(_) => Self::account(route, tables, id).await,
		}
	}

	/// What `route`'s package does while its users' devices are off, `None`
	/// where it says nothing or this runtime does none of it.
	async fn declared(route: &AsyncEntity) -> Result<Option<Background>> {
		route
			.with_state::<(LinkedPackageQuery, Query<(), With<Self>>), _>(
				|entity, (linked, declared)| match declared.is_empty() {
					true => Ok(None),
					false => linked
						.get(entity)?
						.package()
						.body()
						.try_get::<Background>(),
				},
			)
			.await?
	}

	/// The scope it asks an account for: its space for the package, where the
	/// copy of its records and their whereabouts are, that copy's files, and
	/// nothing else.
	async fn scope(route: &AsyncEntity) -> Result<String> {
		let space = route
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity)?.upstream()?.space_key()
			})
			.await??;
		format!(
			"{} {} {}",
			AtprotoOAuth::ATPROTO,
			AtprotoOAuth::package_scope(&space),
			RuntimeCopy::SCOPE,
		)
		.xok()
	}

	/// The host `route` asks to work through, refused where it does not.
	async fn required(
		route: &AsyncEntity,
	) -> Result<(BackgroundClient, Option<TableStore>)> {
		Self::host(route).await?.ok_or_else(|| {
			HttpError::new(
				StatusCode::NOT_FOUND,
				"this runtime does nothing while a user's devices are off",
			)
			.into()
		})
	}

	async fn metadata(route: &AsyncEntity) -> Result<Response> {
		let (host, _) = Self::required(route).await?;
		host.metadata(&Self::scope(route).await?)?
			.xmap(|metadata| Response::ok_text(metadata.to_json_string()))
			.with_content_type(MediaType::Json)
			.xok()
	}

	/// Take what a person came back from their PDS with, and send them on to
	/// the page they began on.
	async fn land(route: &AsyncEntity, request: Request) -> Result<Response> {
		let (host, claims) = Self::required(route).await?;
		let did =
			host.account_of(request.get_param("state").unwrap_or_default())?;
		let (tables, id) = Self::partition(route, &did).await?;
		// it may have ended while they were away
		let turn = match AccountHost::of(route).await? {
			Some(terms) => {
				let turn = terms.turn(&did, &tables, KeptWork::Call).await?;
				let refusal = match &turn {
					Some(turn) => turn.refusal().cloned(),
					None => HostRefusal::Unasked.xsome(),
				};
				if let Some(refusal) = refusal {
					return Err(refusal.into());
				}
				turn
			}
			None => None,
		};
		let account = host.account(tables.clone(), claims, &id)?;
		let landed = request.url().to_string();
		let back = host.finish(&account, &landed).await?;
		account.ask_copy(&tables).await?;
		// or as its server was asked
		if let Some(turn) = turn
			&& turn.is_ended().await?
		{
			if let Some(agreed) = Self::agreed(route, &tables, &id).await? {
				agreed.stop().await?;
			}
			return Err(HostRefusal::Unasked.into());
		}
		match back {
			Some(back) => Response::temporary_redirect(back.as_str()),
			None => Response::ok_text(
				"Done. This keeps working while your devices are off. You may \
				 close this page.",
			),
		}
		.xmap(Self::private)
		.xok()
	}

	/// `response`, kept by no cache and telling no other site where it was.
	fn private(mut response: Response) -> Response {
		let headers = &mut response.parts.headers;
		headers
			.set::<header::CacheControl>(CacheHeaders::no_store().value(None));
		headers.set_raw("referrer-policy", "no-referrer");
		response
	}

	/// The partition `did` has of the tables `route`'s package keeps its users'
	/// records in.
	async fn partition(
		route: &AsyncEntity,
		did: &Did,
	) -> Result<(TableStore, PartitionId)> {
		let package = PackageCollections::of(route).await?.package;
		let id = RuntimeTableStore::partition_id(did, &package)?;
		let tables = RuntimeTableStore::resolve(route).await?;
		(tables.partition(id.clone())?, id).xok()
	}

	/// The gate of `vendor`'s callback.
	async fn gate(route: &AsyncEntity, vendor: &str) -> Result<CallbackGate> {
		let vendor = SmolStr::from(vendor);
		route
			.with_state::<Query<&CallbackGate>, _>(move |_, gates| {
				gates
					.iter()
					.find(|gate| gate.provider().id() == vendor)
					.cloned()
					.ok_or_else(|| {
						HttpError::new(
							StatusCode::NOT_FOUND,
							format!("this runtime answers no `{vendor}`"),
						)
						.into()
					})
			})
			.await?
	}

	/// Do what the person asks whose partition `id` is `tables`.
	pub(crate) async fn answer(
		route: &AsyncEntity,
		tables: &TableStore,
		id: &PartitionId,
		ask: BackgroundOp,
	) -> Result<BackgroundStanding> {
		let declared = Self::declared(route).await?;
		if declared.is_none()
			&& matches!(
				ask,
				BackgroundOp::Begin { .. } | BackgroundOp::Connect { .. }
			) {
			Self::required(route).await?;
			bevybail!(
				"this package does nothing while a user's devices are off: \
				 `<Background reason=\"..\"/>` says what it would"
			);
		}
		let Some(account) = Self::account(route, tables, id).await? else {
			return BackgroundStanding::default().xok();
		};
		let reason = declared.map(|declared| declared.reason);
		let mut consent = None;
		match ask {
			BackgroundOp::Describe => {}
			BackgroundOp::Begin { back } => {
				let (host, _) = Self::required(route).await?;
				consent = host
					.begin(
						&account,
						&Self::scope(route).await?,
						reason.clone().unwrap_or_default(),
						back,
					)
					.await?
					.xsome();
			}
			BackgroundOp::Stop => account.stop().await?,
			BackgroundOp::Connect { vendor, token } => {
				if account.grant().await?.is_none() {
					return Err(BackgroundUnagreed.into());
				}
				let gate = Self::gate(route, &vendor).await?;
				let names = gate.prove(token.secret()).await?;
				account.connect(&vendor, &token.secret(), &names).await?;
			}
			BackgroundOp::Disconnect { vendor } => {
				account.disconnect(&vendor).await?;
			}
		}
		let agreed = account.grant().await?.map(|grant| BackgroundAgreed {
			reason: grant.reason,
			since: grant.agreed,
			is_unconfirmed: grant.is_moved || grant.is_refused,
		});
		BackgroundStanding {
			reason,
			agreed,
			vendors: account.vendors().await?,
			consent,
		}
		.xok()
	}

	/// Answer what a vendor posted to `route`, whose gate says whose each part
	/// is: every account's told apart, and the vendor told so only once all of
	/// them have it for good, so it sends whatever was lost again.
	pub(crate) async fn deliver(
		route: &AsyncEntity,
		parent: &AsyncEntity,
		request: Request,
	) -> Result<Response> {
		let gate =
			route
				.get::<CallbackGate, _>(Clone::clone)
				.await
				.map_err(|_| {
					bevyhow!(
						"`{}` answers a vendor, and no `CallbackGate` beside it \
					 says which",
						request.path_string()
					)
				})?;
		let vendor = gate.provider().id();
		let path = request.path_string();
		let (parts, body) = request.into_parts();
		let body = body.into_bytes_within(CallbackGate::MAX_BODY).await?;
		let read = gate.provider().read(parts, body, Timestamp::now()).await?;
		let deliveries = match read {
			CallbackRead::Answer(response) => return response.xok(),
			CallbackRead::Deliveries(deliveries) => deliveries,
		};
		// each customer's in the order they came, none waiting on another's
		let mut customers = Vec::<(SmolStr, Vec<CallbackDelivery>)>::new();
		for delivery in deliveries {
			match customers
				.iter_mut()
				.find(|(name, _)| *name == delivery.name)
			{
				Some((_, held)) => held.push(delivery),
				None => customers.push((delivery.name.clone(), vec![delivery])),
			}
		}
		let claims = PackageTableStore::resolve(parent).await?;
		let answered_by = Instant::now() + gate.provider().patience();
		let lost = async_ext::join_all_bounded(
			Self::ANSWERED_AT_ONCE,
			customers.into_iter().map(async |(_, deliveries)| {
				let mut is_lost = false;
				for delivery in deliveries {
					is_lost |= !Self::deliver_by(
						parent,
						&claims,
						&vendor,
						&path,
						delivery,
						answered_by,
					)
					.await;
				}
				is_lost
			}),
		)
		.await;
		match lost.contains(&true) {
			true => Response::from_status(StatusCode::SERVICE_UNAVAILABLE),
			false => Response::ok(),
		}
		.xok()
	}

	/// Deliver `delivery` of a post to be answered by `answered_by`: whether
	/// the vendor may forget it, being kept or having failed for as long as one is asked
	/// for ([`CallbackFailure::MOST`]).
	///
	/// An account taking longer than the vendor is kept waiting goes on to its
	/// end, the delivery changing nothing once it comes again.
	async fn deliver_by(
		parent: &AsyncEntity,
		claims: &TableStore,
		vendor: &SmolStr,
		path: &str,
		delivery: CallbackDelivery,
		answered_by: Instant,
	) -> bool {
		let once = CallbackGate::once_id(vendor, &delivery);
		let name = delivery.name.clone();
		let (send, recv) = OnceValue::oneshot();
		let begun = parent
			.run_async_local({
				let (claims, vendor) = (claims.clone(), vendor.clone());
				let path = path.to_string();
				async move |parent: AsyncEntity| {
					send.signal(
						Self::deliver_one(
							&parent, &claims, &vendor, &path, &delivery,
						)
						.await,
					);
				}
			})
			.await;
		let left = answered_by.saturating_duration_since(Instant::now());
		let delivered = match begun {
			Ok(()) => match async_ext::timeout(left, recv.answer()).await {
				Ok(answer) => answer.unwrap_or_else(|| {
					Err(bevyhow!("it was stopped before it was done"))
				}),
				Err(_) => Err(bevyhow!("it takes too long")),
			},
			Err(err) => Err(err),
		};
		let Err(err) = delivered else {
			return true;
		};
		let is_asked = match CallbackFailure::note(
			claims,
			&once,
			Timestamp::now(),
		)
		.await
		{
			Ok(is_asked) => is_asked,
			Err(err) => {
				error!("a failure of `{vendor}`'s could not be noted: {err}");
				true
			}
		};
		match is_asked {
			true => {
				warn!("what `{vendor}` told `{name}` is asked for again: {err}")
			}
			false => error!(
				"what `{vendor}` told `{name}` is given up, having failed for \
				 an hour: {err}"
			),
		}
		!is_asked
	}

	/// Have the action at `path` answer `delivery` for the account it is for,
	/// dropped where it is nobody's.
	async fn deliver_one(
		parent: &AsyncEntity,
		claims: &TableStore,
		vendor: &str,
		path: &str,
		delivery: &CallbackDelivery,
	) -> Result {
		let Some(claim) =
			CallbackClaim::find(claims, vendor, &delivery.name).await?
		else {
			debug!("`{vendor}` told of `{}`, which is nobody's", delivery.name);
			return OK;
		};
		let (tables, _) = Self::partition(parent, &claim.did).await?;
		let answer = tables
			.call(
				Request::post(path)
					.with_body(MediaType::Json.serialize(delivery)?)
					.with_content_type(MediaType::Json),
			)
			.await?;
		// it took back what it agreed to
		if answer
			.headers()
			.first_raw(BackgroundAccount::NOT_LET)
			.is_some()
		{
			return CallbackClaim::forget(claims, None, &claim.did).await;
		}
		// failing it would have the vendor give up the address every account
		// is reached by
		if answer
			.headers()
			.first_raw(BackgroundAccount::NOT_NOW)
			.is_some()
		{
			warn!(
				"what `{vendor}` told `{}` is dropped: {}",
				delivery.name,
				answer.text().await?
			);
			return OK;
		}
		answer.into_result().await?;
		tables.kept().await
	}

	/// Whether the runtime keeps no more the records of the account `scope` is.
	async fn is_closed(
		route: &AsyncEntity,
		scope: &PartitionScope,
	) -> Result<bool> {
		let package = PackageCollections::of(route).await?;
		RuntimeRecords::new(scope.direct().clone(), &package.collections)
			.standing()
			.await
			.map(|standing| {
				matches!(standing.state, RuntimeState::Closed { .. })
			})
	}

	/// `request` of `action` in the partition `scope` is, as it is to run, or
	/// what to answer where it does not.
	pub(crate) async fn admit(
		route: &AsyncEntity,
		action: PartitionAction,
		scope: &PartitionScope,
		mut request: Request,
	) -> Result<Result<Request, Response>> {
		let wake = request.extensions.get::<Wake>().cloned();
		let account = match scope.id() {
			Some(id) => Self::agreed(route, scope.direct(), id).await?,
			None => None,
		};
		let most = Self::declared(route)
			.await?
			.map_or(0, |background| background.runs_per_hour);
		let leave = match (&account, &wake) {
			(None, _) => BackgroundVerdict::None,
			// its package does nothing then any more, so gives back what it had
			(Some(account), _) if most == 0 => {
				account.stop().await?;
				BackgroundVerdict::Stopped
			}
			// one that moved its records on lets the runtime they went to
			(Some(account), _)
				if (wake.is_some() || action == PartitionAction::Callback)
					&& Self::is_closed(route, scope).await? =>
			{
				account.stop().await?;
				BackgroundVerdict::Stopped
			}
			(Some(account), Some(_)) if action == PartitionAction::Account => {
				account.admit(most).await?
			}
			(Some(account), _) => account.confirm().await?,
		};
		let account = account.filter(|_| leave == BackgroundVerdict::Run);
		let refuse = |status: StatusCode, reason: &str| {
			Ok(Err(Response::status_text(status, reason.to_string())))
		};
		match (action, wake) {
			(PartitionAction::Callback, None) => {
				let Some(account) = account else {
					return match leave {
						BackgroundVerdict::Later(_) => refuse(
							StatusCode::SERVICE_UNAVAILABLE,
							"whether the account still lets this be done is \
							 not known",
						),
						_ => {
							let mut refused = Response::status_text(
								StatusCode::GONE,
								"the account lets nothing be done while its \
								 devices are off",
							);
							refused
								.parts
								.headers
								.set_raw(BackgroundAccount::NOT_LET, "true");
							Ok(Err(refused))
						}
					};
				};
				let vendor = route
					.get::<CallbackGate, _>(|gate| gate.provider().id())
					.await?;
				let (parts, body) = request.into_parts();
				let body =
					body.into_bytes_within(CallbackGate::MAX_BODY).await?;
				let delivery = MediaType::Json.deserialize(&body)?;
				let once = CallbackGate::once_id(&vendor, &delivery);
				if account.is_repeat(scope, &once).await? {
					return Ok(Err(Response::ok()));
				}
				request = Request::from_parts(parts, body.into());
				account.ask_copy(scope.store()).await?;
				request.extensions.insert(account);
			}
			(PartitionAction::Account, None) => {
				if let Some(account) = account {
					// what it writes may be the last this device sends
					account.ask_copy(scope.store()).await?;
					request.extensions.insert(account);
				}
			}
			(
				PartitionAction::Account | PartitionAction::Runtime,
				Some(wake),
			) => {
				let Some(account) = account else {
					let table = scope.store().table::<Wake>();
					match leave {
						// forgotten with the rest
						BackgroundVerdict::Stopped => {}
						BackgroundVerdict::Later(due) => {
							table.put(Wake { due, ..wake }).await?;
						}
						_ => {
							table.put(wake.hold()).await?;
						}
					}
					return Ok(Err(Response::ok()));
				};
				if action == PartitionAction::Account {
					account.ask_copy(scope.store()).await?;
				}
				request.extensions.insert(account);
			}
			_ => {
				return refuse(
					StatusCode::NOT_FOUND,
					"this is run by the clock or by a vendor, never both and \
					 by nobody else",
				);
			}
		}
		Ok(Ok(request))
	}
}

/// Copies what an account's records became to its own PDS, woken within an hour
/// of a change ([`BackgroundAccount::copy`]).
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PartitionAction = PartitionAction::Runtime)]
pub async fn CopyAccountRecords(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let route = cx.caller.clone();
	let scope = PartitionScope::of(&cx.input)?;
	let account = BackgroundAccount::of(&cx.input)?;
	let package = PackageCollections::of(&route).await?;
	let limit = match cx.input.extensions.get::<KeptTurn>() {
		Some(turn) => turn.records_bytes(),
		None => RuntimeTableStore::of(&route).await?.account_bytes,
	};
	let records =
		RuntimeRecords::new(scope.direct().clone(), &package.collections)
			.with_limit(limit);
	let host = ServeRecords::host(&route).await?.ok_or_else(|| {
		bevyhow!("a runtime is known by its site: `<RuntimeConfig homepage>`")
	})?;
	account
		.copy(&records, &package.package, &RecordsClient::service(&host))
		.await?;
	Response::ok().xok()
}
