use super::pace::PaceKeeper;
use super::*;
use crate::client::key_auth::BaseSegments;
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use std::sync::Arc;

/// How a request reaches a product: [`Request::send`] unless a client is given
/// another, ie a test's stand-in. One that fails before the request leaves
/// answers a [`RequestNotSent`].
pub type ApiTransport =
	Arc<dyn Fn(Request) -> SendBoxedFuture<Result<Response>> + Send + Sync>;

/// What a caller adds to every request before it is authorized, ie the tenant
/// it is about, see [`ApiClient::with_shaper`].
pub type ApiShaper = Arc<
	dyn Fn(ApiRequest) -> SendBoxedFuture<Result<ApiRequest>> + Send + Sync,
>;

/// A request an [`ApiShaper`] shapes, still apart from the base it goes under.
#[derive(Debug)]
pub struct ApiRequest {
	/// The base url: a segment pushed here lands between it and the request's
	/// path, and another url sends the request elsewhere.
	pub base: Url,
	/// The request, its path relative to the base.
	pub request: Request,
}

/// Sends a vendor's calls: authorized, paced, read and retried one way.
///
/// - **Authorized** through its [`RequestAuth`], which is asked to recover
///   once where the reply is [`ApiFailureKind::Unauthorized`].
/// - **Read** by its [`ReplyReader`], a refusal being an [`ApiError`].
/// - **Sent again** as its [`Backoff`] has it, three attempts by default. A
///   [`Throttled`] call did not happen, so it waits until the vendor's own
///   time, or by the backoff where none is named, a second and then twice the
///   last by default, whatever its [`Resend`]. An [`Unavailable`] or a lost
///   connection is sent again where the [`Resend`] allows it, and is otherwise
///   an [`OutcomeUnknown`] saying where to look, as is a
///   [`Keyed`](Resend::Keyed) call given up on once one of its attempts was
///   lost, unless the request never left ([`RequestNotSent`]). A wait past the
///   client's patience is answered as the error, holding the time. A streamed
///   body is sent once.
/// - **Redirected** only where it reads: a write's `3xx` is answered, since
///   following one repeats the write or turns it into a read.
///
/// An error is written from the request as it stood before it was authorized,
/// with whatever authorizing it added removed from what the vendor said.
///
/// [`Throttled`]: ApiFailureKind::Throttled
/// [`Unavailable`]: ApiFailureKind::Unavailable
/// [`OutcomeUnknown`]: ApiFailureKind::OutcomeUnknown
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use std::sync::Arc;
/// # async_ext::block_on(async {
/// let client = ApiClient::new(
/// 	"beetmania",
/// 	Url::parse("https://api.beet.example/v1")?,
/// 	Arc::new(NoAuth),
/// 	StatusReader,
/// )
/// .with_transport(Arc::new(|request| {
/// 	Box::pin(async move {
/// 		Response::ok_text(request.path().join("/")).xok()
/// 	})
/// }));
/// client
/// 	.send("list boards", Request::get("/boards"), Resend::Safe)
/// 	.await?
/// 	.body
/// 	.xpect_eq("v1/boards");
/// # Ok::<_, BevyError>(())
/// # }).unwrap();
/// ```
#[derive(Clone)]
pub struct ApiClient {
	product: &'static str,
	base: Url,
	auth: Arc<dyn RequestAuth>,
	reader: Arc<dyn ReplyReader>,
	headers: Vec<(SmolStr, SmolStr)>,
	shapers: Vec<ApiShaper>,
	pace: Option<PaceKeeper>,
	/// [`with_backoff`](Self::with_backoff), the default where `None`.
	backoff: Option<Backoff>,
	patience: Duration,
	/// What a request carries in its body that no error may quote.
	secrets: Vec<SmolStr>,
	transport: Option<ApiTransport>,
}

impl core::fmt::Debug for ApiClient {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("ApiClient")
			.field("product", &self.product)
			.finish_non_exhaustive()
	}
}

impl ApiClient {
	/// The longest wait slept rather than answered, unless a client is given
	/// another.
	pub const PATIENCE: Duration = Duration::from_secs(60);
	/// The first wait after a throttle that names none, by a client given no
	/// backoff.
	const THROTTLED: Duration = Duration::from_secs(1);

	/// `product`'s api under `base`, authorized by `auth` and read by
	/// `reader`.
	pub fn new(
		product: &'static str,
		base: Url,
		auth: Arc<dyn RequestAuth>,
		reader: impl ReplyReader,
	) -> Self {
		Self {
			product,
			base,
			auth,
			reader: Arc::new(reader),
			headers: default(),
			shapers: default(),
			pace: None,
			backoff: None,
			patience: Self::PATIENCE,
			secrets: default(),
			transport: None,
		}
	}

	/// Send through `transport` in place of the network, ie a mock.
	pub fn with_transport(mut self, transport: ApiTransport) -> Self {
		self.transport = Some(transport);
		self
	}

	/// A header on every request that does not set it itself, ie `accept` or
	/// `Notion-Version`.
	pub fn with_header(mut self, name: &str, value: &str) -> Self {
		self.headers.push((name.into(), value.into()));
		self
	}

	/// Pass every request through `shaper` before it is authorized, after any
	/// given before it: how a header, a segment of the path or the base itself
	/// comes from something that must be awaited. Run once for each
	/// [`send`](Self::send), its error answered as it is and nothing sent.
	pub fn with_shaper(mut self, shaper: ApiShaper) -> Self {
		self.shapers.push(shaper);
		self
	}

	/// Hold every clone together to the pace the vendor publishes.
	pub fn with_pace(mut self, pace: Pace) -> Self {
		self.pace = Some(PaceKeeper::new(pace));
		self
	}

	/// How many attempts a call has and how long apart, where the vendor names no
	/// time. The default gives a throttle up within a few seconds, so a quota
	/// counted by the minute wants one that outlasts it.
	pub fn with_backoff(mut self, backoff: Backoff) -> Self {
		self.backoff = Some(backoff);
		self
	}

	/// The longest wait slept rather than answered, [`PATIENCE`](Self::PATIENCE)
	/// by default.
	pub fn with_patience(mut self, patience: Duration) -> Self {
		self.patience = patience;
		self
	}

	/// Remove `secrets`, which a request carries in its body, from every
	/// error.
	#[cfg(feature = "oauth")]
	pub(crate) fn with_secrets(mut self, secrets: Vec<SmolStr>) -> Self {
		self.secrets = secrets;
		self
	}

	/// The product called, ie `trello`.
	pub fn product(&self) -> &'static str { self.product }

	/// What reads this product's replies.
	pub(super) fn reader(&self) -> &dyn ReplyReader { self.reader.as_ref() }

	/// Send `request`, its path relative to the base, naming it `action` in
	/// errors. A whole url is sent as it is where it is under the base, ie the
	/// next page a vendor links, and refused anywhere else, since it would be
	/// handed the credential.
	///
	/// ## Errors
	/// Errors with an [`ApiError`] for anything the product says or does not
	/// say, and with their own for the auth and a shaper.
	pub fn send(
		&self,
		action: &str,
		request: Request,
		resend: Resend,
	) -> SendBoxedFuture<Result<ApiResponse>> {
		let (this, action) = (self.clone(), SmolStr::new(action));
		Box::pin(
			async move { this.send_request(action, request, resend).await },
		)
	}

	async fn send_request(
		&self,
		action: SmolStr,
		request: Request,
		resend: Resend,
	) -> Result<ApiResponse> {
		// the waits up front, so no rng is held across an await and the
		// future stays `Send`
		let waits = self
			.backoff
			.clone()
			.unwrap_or_default()
			.iter()
			.map(|frame| frame.next_attempt)
			.collect::<Vec<_>>();
		let mut waits = waits.into_iter();
		let mut recovered = false;
		// the wait after a throttle naming none, and whether an attempt that
		// may have acted was lost
		let mut throttled = Self::THROTTLED;
		let mut lost = false;
		let mut request = self.address(&action, request).await?;
		loop {
			let again = Self::replay(&request);
			let plain = request.request_parts().clone();
			let authorized = self.auth.authorize(request).await?;
			let scrub =
				CredentialScrub::new(&plain, &authorized, &self.secrets);

			// ask, and read what came of it
			let (failure, not_sent) = match self
				.exchange(authorized)
				.await
				.map_err(|failure| {
					self.give_up(&action, failure, lost, &resend)
				})? {
				Ok((parts, body)) => {
					let Some(failure) = self.reader.read(
						&action,
						parts.status,
						&parts.headers,
						&body,
					) else {
						return ApiResponse {
							parts,
							body,
							resend,
							product: self.product.into(),
							action,
						}
						.xok();
					};
					let failure = scrub.failure(ApiFailure {
						status: parts.status.as_u16(),
						..failure
					});
					if failure.kind == ApiFailureKind::Unauthorized
						&& !recovered && let Some(again) = again
					{
						let refused = AuthFailure {
							status: parts.status,
							code: failure.code.clone(),
							message: failure.message.clone(),
							headers: parts.headers,
						};
						if !self.auth.recover(&refused).await? {
							return Err(self.error(action, failure).into());
						}
						recovered = true;
						request = again;
						continue;
					}
					(failure, false)
				}
				Err(err) => {
					let not_sent = err.is::<RequestNotSent>();
					let said = match not_sent {
						true => "the request never left",
						false => "no answer came",
					};
					let message = format!("{said}: {}", scrub.transport(&err));
					(
						ApiFailure::new(ApiFailureKind::Unavailable, message),
						not_sent,
					)
				}
			};

			// send it again where that repeats nothing, once it may help
			let now = Timestamp::now();
			let wait = waits.next().flatten().map(|wait| {
				failure
					.retry_at
					.map(|at| Self::until(at, now))
					.unwrap_or_else(|| match failure.kind {
						ApiFailureKind::Throttled if self.backoff.is_none() => {
							let wait = throttled;
							throttled = wait * 2;
							wait
						}
						_ => wait,
					})
			});
			lost |= failure.kind == ApiFailureKind::Unavailable
				&& !not_sent && resend != Resend::Safe;
			let repeats =
				lost && !resend.is_safe_at(now + wait.unwrap_or_default());
			let helps = !repeats
				&& matches!(
					failure.kind,
					ApiFailureKind::Throttled | ApiFailureKind::Unavailable
				);
			match (wait, again) {
				(Some(wait), Some(again)) if helps && wait <= self.patience => {
					debug!(
						"{} `{action}` answered {}, asking again in {wait:?}",
						self.product, failure.kind
					);
					Self::sleep(wait).await;
					request = again;
				}
				_ => {
					return Err(self
						.give_up(&action, failure, lost, &resend)
						.into());
				}
			}
		}
	}

	/// `request` shaped and under its base, with the client's headers.
	async fn address(
		&self,
		action: &SmolStr,
		request: Request,
	) -> Result<Request> {
		let mut shaped = ApiRequest {
			base: self.base.clone(),
			request,
		};
		for shaper in &self.shapers {
			shaped = shaper(shaped).await?;
		}
		let ApiRequest { base, mut request } = shaped;
		let own = request.url().clone();
		let segments = base.path().len();
		// a whole url keeps its path past the base's, the rest being the same
		let path = match own.authority() {
			None => own.path().as_slice(),
			Some(_)
				if own.scheme() == base.scheme()
					&& own.authority() == base.authority()
					&& own.path().starts_with(base.path()) =>
			{
				&own.path()[segments..]
			}
			Some(_) => {
				return Err(self
					.error(
						action.clone(),
						ApiFailure::new(
							ApiFailureKind::Invalid,
							"the request is for an address outside this \
							product's, which its credential is not for",
						),
					)
					.into());
			}
		};
		if path.iter().any(|segment| segment == "." || segment == "..") {
			return Err(self
				.error(
					action.clone(),
					ApiFailure::new(
						ApiFailureKind::Invalid,
						"the request's path climbs out of itself",
					),
				)
				.into());
		}
		let slash = match path.is_empty() {
			true => base.has_trailing_slash(),
			false => own.has_trailing_slash(),
		};
		let mut url = base
			.clone()
			.with_path([base.path().as_slice(), path].concat())
			.with_trailing_slash(slash);
		url.params_mut().extend(own.params().iter().cloned());
		*request.url_mut() = url;

		request.extensions.insert(BaseSegments(segments));
		for (name, value) in &self.headers {
			if !request.headers().contains_raw(name) {
				request.headers_mut().set_raw(name, value.as_str());
			}
		}
		if !matches!(request.method(), HttpMethod::Get | HttpMethod::Head) {
			request.redirects = Redirects::None;
		}
		request.xok()
	}

	/// A copy of `request` to send again, `None` for a streamed body.
	fn replay(request: &Request) -> Option<Request> {
		let mut again = Request::from_parts(
			request.request_parts().clone(),
			request.body.try_clone()?,
		)
		.with_redirects(request.redirects)
		.with_trust(request.trust.clone())
		.with_bounds(request.bounds);
		again.extensions = request.extensions.clone();
		again.xsome()
	}

	/// The error of a call `failure` ended. A refusal of the vendor's own is the
	/// answer, where a wait given up on says nothing of an attempt that was
	/// `lost`.
	fn give_up(
		&self,
		action: &SmolStr,
		failure: ApiFailure,
		lost: bool,
		resend: &Resend,
	) -> ApiError {
		let is_wait = matches!(
			failure.kind,
			ApiFailureKind::Throttled | ApiFailureKind::Unavailable
		);
		let failure = match lost && is_wait {
			true => ApiFailure {
				kind: ApiFailureKind::OutcomeUnknown,
				message: format!("{}: {}", failure.message, resend.look()),
				..failure
			},
			false => failure,
		};
		self.error(action.clone(), failure)
	}

	/// Send `request` in its turn and read the answer whole, the inner error
	/// the transport's, the outer one a turn too far off to wait for.
	async fn exchange(
		&self,
		request: Request,
	) -> Result<Result<(ResponseParts, Bytes)>, ApiFailure> {
		let _turn = match &self.pace {
			Some(pace) => match pace.turn(self.patience).await {
				Ok(turn) => Some(turn),
				Err(wait) => {
					return Err(ApiFailure {
						retry_at: Some(Timestamp::now() + wait),
						..ApiFailure::new(
							ApiFailureKind::Throttled,
							"not sent, the calls allowed for now being spent",
						)
					});
				}
			},
			None => None,
		};
		let sent = match &self.transport {
			Some(transport) => transport(request).await,
			None => request.send().await,
		};
		match sent {
			Ok(response) => {
				let (parts, body) = response.into_parts();
				body.into_bytes().await.map(|body| (parts, body))
			}
			Err(err) => Err(err),
		}
		.xok()
	}

	fn error(&self, action: SmolStr, failure: ApiFailure) -> ApiError {
		ApiError {
			product: self.product.into(),
			action,
			failure,
		}
	}

	/// How long after `now` `time` is, zero where it is past.
	fn until(time: Timestamp, now: Timestamp) -> Duration {
		Duration::from_millis((time.millis() - now.millis()).max(0) as u64)
	}

	/// Sleep for `wait`, the future `Send` on every target: a js timer is
	/// polled only on the thread that made it.
	pub(super) async fn sleep(wait: Duration) {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				send_wrapper::SendWrapper::new(time_ext::sleep(wait)).await;
			} else {
				time_ext::sleep(wait).await;
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use std::sync::Mutex;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	const ONCE: Resend = Resend::Once {
		look: "look in Sent",
	};

	/// A product answering each call with the next of `answers`, keeping the
	/// url and headers of every request it saw.
	#[derive(Clone, Default)]
	struct Product {
		answers: Arc<Mutex<Vec<Result<Response>>>>,
		seen: Arc<Mutex<Vec<(String, HeaderMap)>>>,
	}

	impl Product {
		fn new(answers: impl IntoIterator<Item = Result<Response>>) -> Self {
			let mut answers = answers.into_iter().collect::<Vec<_>>();
			answers.reverse();
			Self {
				answers: Arc::new(Mutex::new(answers)),
				..default()
			}
		}

		fn client(&self, auth: impl RequestAuth) -> ApiClient {
			let this = self.clone();
			ApiClient::new(
				"beetmania",
				Url::parse("https://api.beet.example/v1").unwrap(),
				Arc::new(auth),
				StatusReader,
			)
			.with_transport(Arc::new(move |request| {
				this.seen.lock().unwrap().push((
					request.url().to_string(),
					request.headers().clone(),
				));
				let answer = this.answers.lock().unwrap().pop().unwrap();
				Box::pin(async move { answer })
			}))
		}

		fn calls(&self) -> usize { self.seen.lock().unwrap().len() }

		fn url(&self, index: usize) -> String {
			self.seen.lock().unwrap()[index].0.clone()
		}
	}

	fn status(status: u16) -> Result<Response> {
		Response::from_status(StatusCode::new(status)).xok()
	}

	fn lost() -> Result<Response> { bevybail!("connection reset by peer") }

	fn failure(result: Result<ApiResponse>) -> ApiFailure {
		result
			.unwrap_err()
			.downcast_ref::<ApiError>()
			.unwrap()
			.failure
			.clone()
	}

	fn key(key: &str, placement: KeyPlacement) -> KeyAuth {
		let label = SecretRef::new("KEY");
		KeyAuth {
			secret: StoredSecret::new(
				SecretStore::new(
					MemorySecretStore::default()
						.with_value(&label, &SecretValue::new(key)),
				),
				label,
			),
			placement,
		}
	}

	/// A lost answer is asked for again only where that repeats nothing.
	#[beet_core::test]
	async fn resends_what_is_safe() {
		for answer in [lost, || status(503)] {
			let product = Product::new([answer(), status(200)]);
			product
				.client(NoAuth)
				.send("read", Request::get("/cards"), Resend::Safe)
				.await
				.unwrap();
			product.calls().xpect_eq(2);

			let product = Product::new([answer(), status(200)]);
			let until = Timestamp::now() + Duration::from_secs(60);
			product
				.client(NoAuth)
				.send("pay", Request::post("/pay"), Resend::Keyed { until })
				.await
				.unwrap();
			product.calls().xpect_eq(2);

			// a key the vendor has forgotten guards nothing
			let product = Product::new([answer(), status(200)]);
			let until = Timestamp::now();
			product
				.client(NoAuth)
				.send("pay", Request::post("/pay"), Resend::Keyed { until })
				.await
				.xmap(failure)
				.kind
				.xpect_eq(ApiFailureKind::OutcomeUnknown);
			product.calls().xpect_eq(1);

			let product = Product::new([answer(), status(200)]);
			let failed = product
				.client(NoAuth)
				.send("send mail", Request::post("/mail"), ONCE)
				.await
				.xmap(failure);
			failed.kind.xpect_eq(ApiFailureKind::OutcomeUnknown);
			failed.message.xpect_contains("look in Sent");
			product.calls().xpect_eq(1);
		}
	}

	/// What a keyed call came to is unknown once an attempt was lost, whatever
	/// refuses the next for a while.
	#[beet_core::test]
	async fn keeps_what_was_lost() {
		let throttled = || {
			Response::from_status(StatusCode::new(429))
				.with_header("retry-after", "3600")
				.xok()
		};
		let until = Timestamp::now() + Duration::from_secs(60 * 60 * 24);
		for (resend, kind) in [
			(Resend::Keyed { until }, ApiFailureKind::OutcomeUnknown),
			(Resend::Safe, ApiFailureKind::Throttled),
		] {
			let product = Product::new([lost(), throttled()]);
			let failed = product
				.client(NoAuth)
				.send("pay", Request::post("/pay"), resend)
				.await
				.xmap(failure);
			failed.kind.xpect_eq(kind);
			failed.retry_at.is_some().xpect_true();
			product.calls().xpect_eq(2);
		}
	}

	/// A request that never left did not happen, nor did one refused for pace.
	#[beet_core::test]
	async fn resends_what_did_not_happen() {
		let product = Product::new([
			Err(RequestNotSent::new("host not found").into()),
			Response::from_status(StatusCode::new(429))
				.with_header("retry-after", "0")
				.xok(),
			status(200),
		]);
		product
			.client(NoAuth)
			.send("send mail", Request::post("/mail"), ONCE)
			.await
			.unwrap();
		product.calls().xpect_eq(3);

		// and giving up on one says it is down, not that it may have happened
		let product = Product::new(
			(0..3).map(|_| Err(RequestNotSent::new("host not found").into())),
		);
		let failed = product
			.client(NoAuth)
			.send("send mail", Request::post("/mail"), ONCE)
			.await
			.xmap(failure);
		(failed.kind, failed.status).xpect_eq((ApiFailureKind::Unavailable, 0));
		product.calls().xpect_eq(3);
	}

	/// A vendor naming no time is asked as often as the client's backoff has it.
	#[beet_core::test]
	async fn outlasts_a_throttle() {
		let throttled = || (0..4).map(|_| status(429));
		let product = Product::new(throttled());
		product
			.client(NoAuth)
			.send("read", Request::get("/cards"), Resend::Safe)
			.await
			.xmap(failure)
			.kind
			.xpect_eq(ApiFailureKind::Throttled);
		product.calls().xpect_eq(3);

		let product = Product::new(throttled().chain([status(200)]));
		product
			.client(NoAuth)
			.with_backoff(Backoff::new(
				5,
				Duration::from_millis(1),
				Duration::from_millis(5),
			))
			.send("read", Request::get("/cards"), Resend::Safe)
			.await
			.unwrap();
		product.calls().xpect_eq(5);
	}

	/// A wait past the client's patience is the error, holding the time.
	#[beet_core::test]
	async fn answers_a_long_wait() {
		let product =
			Product::new([Response::from_status(StatusCode::new(429))
				.with_header("retry-after", "3600")
				.xok()]);
		let failed = product
			.client(NoAuth)
			.send("read", Request::get("/cards"), Resend::Safe)
			.await
			.xmap(failure);
		failed.kind.xpect_eq(ApiFailureKind::Throttled);
		(ApiClient::until(failed.retry_at.unwrap(), Timestamp::now())
			> Duration::from_secs(3500))
		.xpect_true();
		product.calls().xpect_eq(1);
	}

	/// Every clone shares one pace.
	#[beet_core::test]
	async fn keeps_a_pace() {
		let product = Product::new((0..3).map(|_| status(200)));
		let client = product
			.client(NoAuth)
			.with_pace(Pace {
				at_once: 1,
				per_minute: 2,
				..Pace::UNLIMITED
			})
			.with_patience(Duration::from_secs(1));
		let send = |client: ApiClient| async move {
			client
				.send("read", Request::get("/cards"), Resend::Safe)
				.await
		};
		send(client.clone()).await.unwrap();
		send(client.clone()).await.unwrap();
		let failed = send(client).await.xmap(failure);
		failed.kind.xpect_eq(ApiFailureKind::Throttled);
		failed.retry_at.xpect_some();
		product.calls().xpect_eq(2);
	}

	/// A second's allowance is waited for, whatever the minute's has left.
	#[beet_core::test]
	async fn keeps_a_second() {
		let product = Product::new((0..3).map(|_| status(200)));
		let client = product.client(NoAuth).with_pace(Pace {
			per_second: 2,
			per_minute: 60,
			..Pace::UNLIMITED
		});
		let started = Instant::now();
		for _ in 0..3 {
			client
				.send("read", Request::get("/cards"), Resend::Safe)
				.await
				.unwrap();
		}
		(started.elapsed() >= Duration::from_secs(1)).xpect_true();
	}

	/// An auth whose first credential is refused, recovering each time.
	#[derive(Clone, Default)]
	struct Recovers(Arc<AtomicUsize>);

	impl RequestAuth for Recovers {
		fn authorize(
			&self,
			request: Request,
		) -> SendBoxedFuture<Result<Request>> {
			let token = format!("token-{}", self.0.load(Ordering::SeqCst));
			Box::pin(async move { KeyPlacement::Bearer.place(request, &token) })
		}
		fn recover(&self, _: &AuthFailure) -> SendBoxedFuture<Result<bool>> {
			self.0.fetch_add(1, Ordering::SeqCst);
			Box::pin(async { true.xok() })
		}
	}

	/// A refused credential is recovered once, and refused again it is the
	/// error.
	#[beet_core::test]
	async fn recovers_once() {
		let product = Product::new([status(401), status(200)]);
		product
			.client(Recovers::default())
			.send("send mail", Request::post("/mail"), ONCE)
			.await
			.unwrap();
		product.seen.lock().unwrap()[1]
			.1
			.first_raw("authorization")
			.xpect_eq(Some("Bearer token-1"));
		let product = Product::new([status(401), status(401)]);
		product
			.client(Recovers::default())
			.send("read", Request::get("/cards"), Resend::Safe)
			.await
			.xmap(failure)
			.kind
			.xpect_eq(ApiFailureKind::Unauthorized);
		product.calls().xpect_eq(2);
	}

	/// A shaper's header, segment and base reach the request, its own query
	/// kept, a key in the path landing after the base.
	#[beet_core::test]
	async fn shapes_before_authorizing() {
		let product = Product::new((0..2).map(|_| status(200)));
		let client = product
			.client(key("7:abcdef", KeyPlacement::Path {
				before: "bot".into(),
			}))
			.with_header("accept", "application/json")
			.with_shaper(Arc::new(|mut shaped| {
				Box::pin(async move {
					shaped.base = shaped.base.push("company").push("42");
					shaped.request =
						shaped.request.with_header_raw("x-tenant", "42");
					shaped.xok()
				})
			}));
		client
			.send(
				"list",
				Request::get("/invoices/?page=2").with_accept(MediaType::Text),
				Resend::Safe,
			)
			.await
			.unwrap();
		product.url(0).xpect_eq(
			"https://api.beet.example/v1/company/42/bot7:abcdef/invoices/?page=2",
		);
		let headers = product.seen.lock().unwrap()[0].1.clone();
		headers.first_raw("x-tenant").xpect_eq(Some("42"));
		headers
			.first_raw("accept")
			.unwrap()
			.xpect_contains("text/plain");

		client
			.with_shaper(Arc::new(|mut shaped| {
				Box::pin(async move {
					shaped.base = Url::parse("https://file.beet.example/a")?;
					shaped.xok()
				})
			}))
			.send("list", Request::get("/invoices"), Resend::Safe)
			.await
			.unwrap();
		product
			.url(1)
			.xpect_eq("https://file.beet.example/a/bot7:abcdef/invoices");
	}

	/// A whole url under the base is sent, and one anywhere else never is.
	#[beet_core::test]
	async fn keeps_to_its_base() {
		let product = Product::new([status(200)]);
		let client = product.client(key("hunter22", KeyPlacement::Bearer));
		let send = |url: &str| {
			client.send("next page", Request::get(url), Resend::Safe)
		};
		send("https://api.beet.example/v1/cards?cursor=a")
			.await
			.unwrap();
		product
			.url(0)
			.xpect_eq("https://api.beet.example/v1/cards?cursor=a");
		for url in [
			"https://evil.example/v1/cards",
			"http://api.beet.example/v1/cards",
			"https://api.beet.example/v2/cards",
			"/cards/../../admin",
		] {
			send(url)
				.await
				.xmap(failure)
				.kind
				.xpect_eq(ApiFailureKind::Invalid);
		}
		product.calls().xpect_eq(1);
	}

	/// No error holds a credential, wherever it was placed and whoever
	/// repeats it.
	#[beet_core::test]
	async fn never_quotes_a_credential() {
		struct Echoes;
		impl ReplyReader for Echoes {
			fn read(
				&self,
				_action: &str,
				_status: StatusCode,
				_headers: &HeaderMap,
				body: &[u8],
			) -> Option<ApiFailure> {
				let said = String::from_utf8_lossy(body).to_string();
				ApiFailure {
					code: said.clone().into(),
					field: Some(said.clone().into()),
					..ApiFailure::new(ApiFailureKind::Forbidden, said)
				}
				.xsome()
			}
		}
		for placement in [
			KeyPlacement::Bearer,
			KeyPlacement::Header {
				name: "x-api-key".into(),
				before: "v1:".into(),
				after: "".into(),
			},
			KeyPlacement::BasicUsername,
			KeyPlacement::BasicPassword {
				username: "beet".into(),
			},
			KeyPlacement::BasicPair,
			KeyPlacement::Path {
				before: "bot".into(),
			},
		] {
			for lose in [true, false] {
				let client = ApiClient::new(
					"beetmania",
					Url::parse("https://api.beet.example").unwrap(),
					Arc::new(key("user:hunter2+secret", placement.clone())),
					Echoes,
				)
				.with_transport(Arc::new(move |request| {
					let said = format!(
						"bad key user:hunter2+secret hunter2+secret {} {} {:?}",
						request.url(),
						request.url().path_string(),
						request.headers().first_raw("authorization"),
					);
					Box::pin(async move {
						match lose {
							true => bevybail!("{said}"),
							false => Response::ok_text(said).xok(),
						}
					})
				}));
				let err = client
					.send("read", Request::get("/cards"), ONCE)
					.await
					.unwrap_err();
				for text in [
					err.to_string(),
					format!("{:?}", err.downcast_ref::<ApiError>().unwrap()),
					format!("{client:?}"),
				] {
					text.xpect_contains("beetmania")
						.xnot()
						.xpect_contains("hunter2")
						.xnot()
						// `hunter2` inside `user:hunter2+secret`, encoded
						.xpect_contains("aHVudGVy")
						.xnot()
						.xpect_contains("dXNlcjpo");
				}
			}
		}
	}

	/// A streamed body is sent once, whatever its resend.
	#[beet_core::test]
	async fn sends_a_stream_once() {
		let product = Product::new([status(503), status(200)]);
		let body = futures_lite::stream::once(Ok(Bytes::from_static(b"beets")));
		product
			.client(NoAuth)
			.send(
				"upload",
				Request::put("/file").with_body_stream(body),
				Resend::Safe,
			)
			.await
			.xmap(failure)
			.kind
			.xpect_eq(ApiFailureKind::Unavailable);
		product.calls().xpect_eq(1);
	}
}
