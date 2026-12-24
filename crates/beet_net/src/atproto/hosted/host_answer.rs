//! Every request a [`PdsHost`] is made, answered.
use super::pds_call::*;
use crate::prelude::*;
use beet_core::prelude::*;

impl PdsHost {
	/// The most bytes of a repo brought here at once, held in memory while it
	/// is read.
	const MAX_ARCHIVE: usize = 100_000_000;

	/// The answer to `request`, whatever was asked. The server then calls
	/// [`settle_owed`](Self::settle_owed), once the answer is on its way.
	///
	/// `com.atproto.sync.subscribeRepos` is a socket, so its server's own
	/// ([`log`](Self::log)).
	pub async fn answer(&self, request: Request) -> Response {
		let method = *request.method();
		let bound = request.headers.first_raw("dpop").is_some();
		let asked = request
			.headers
			.first_raw("access-control-request-headers")
			.map(str::to_string);
		let response = match method {
			HttpMethod::Options => Response::from_status(StatusCode::NO_CONTENT),
			_ => match self.try_answer(request).await {
				Ok(response) => response,
				Err(err) => PdsAnswer::refusal(err),
			},
		};
		// any page may call a PDS: nothing here is answered by a cookie
		let response = response
			.with_header("access-control-allow-origin", "*")
			.with_header(
				"access-control-expose-headers",
				"dpop-nonce, www-authenticate, atproto-repo-rev, \
				 atproto-content-labelers, atproto-space-commit, \
				 atproto-space-record, signature-input, signature",
			);
		let response = match method {
			HttpMethod::Options => response
				.with_header(
					"access-control-allow-methods",
					"GET, HEAD, POST, OPTIONS",
				)
				.with_header(
					"access-control-allow-headers",
					asked.as_deref().unwrap_or("*"),
				)
				.with_header("access-control-max-age", "86400"),
			_ => response,
		};
		// each answer to a bound call carries the nonce of the next
		match bound
			&& response.headers.first_raw(DpopNonce::HEADER).is_none()
		{
			true => response.with_header(DpopNonce::HEADER, &self.nonce()),
			false => response,
		}
	}

	async fn try_answer(&self, request: Request) -> Result<Response> {
		let path = request.url().path_string();
		let xrpc = path.strip_prefix("/xrpc/").map(str::to_string);
		let max = match xrpc.as_deref() {
			Some("com.atproto.repo.uploadBlob") => {
				usize::try_from(self.options().limits.file_bytes)
					.unwrap_or(Self::MAX_ARCHIVE)
					.min(Self::MAX_ARCHIVE)
			}
			Some(
				"com.atproto.repo.importRepo"
				| "com.atproto.space.importRepo"
				| "com.atproto.space.importSpaceMeta",
			) => Self::MAX_ARCHIVE,
			_ => PdsCall::MAX_BODY,
		};
		let call = PdsCall::read(request, max).await?;
		if let Some(method) = xrpc {
			return self.xrpc(&method, &call).await;
		}
		let posts = call.parts.method() == &HttpMethod::Post;
		match (path.as_str(), posts) {
			("/.well-known/oauth-protected-resource", false) => {
				self.protected_resource().xok()
			}
			("/.well-known/oauth-authorization-server", false) => {
				self.authorization_server().xok()
			}
			("/.well-known/atproto-did", false) => {
				self.handle_did(&call).await
			}
			("/oauth/par", true) => self.push_request(&call).await,
			(Self::AUTHORIZE_PATH, false) => self.authorize_notice(&call).await,
			("/oauth/token", true) => self.token(&call).await,
			("/oauth/revoke", true) => self.revoke(&call).await,
			_ => Err(PdsRefusal::new(
				"NotFound",
				format!("a PDS answers nothing at `{path}`"),
			)
			.with_status(StatusCode::NOT_FOUND)
			.into()),
		}
	}

	/// The did of the handle the call was made to, a name beneath this
	/// host's domains reaching it as any other would.
	async fn handle_did(&self, call: &PdsCall) -> Result<Response> {
		let host = call.header("host").unwrap_or_default();
		let handle = host.split(':').next().unwrap_or_default();
		let missing = || {
			PdsRefusal::new("HandleNotFound", format!("no one is `{handle}`"))
				.with_status(StatusCode::NOT_FOUND)
		};
		let did = self.find(handle).await.map_err(|_| missing())?;
		match self.listing(&did).await?.status {
			AccountStatus::Active | AccountStatus::Deactivated => {
				Response::ok_text(did.to_string()).xok()
			}
			_ => Err(missing().into()),
		}
	}

	async fn xrpc(&self, name: &str, call: &PdsCall) -> Result<Response> {
		if name == "_health" {
			return PdsAnswer::json(
				value!({ "version": (env!("CARGO_PKG_VERSION")) }),
			)
			.xok();
		}
		let nsid = Nsid::parse(name).map_err(|_| Self::no_method(name))?;
		// said to be another's to answer, so never this host's
		if let Some(service) = call.header(XrpcPds::PROXY_HEADER) {
			return self.forward(service, nsid, call).await;
		}
		let answered = match name.rsplit_once('.') {
			Some((namespace, method)) => {
				Self::check_verb(namespace, method, call)?;
				match namespace {
					"com.atproto.repo" => self.repo_call(method, call).await?,
					"com.atproto.sync" => self.sync_call(method, call).await?,
					"com.atproto.space" => self.space_call(method, call).await?,
					"com.atproto.memberspace" => {
						self.member_call(method, call).await?
					}
					"com.atproto.server" => {
						self.server_call(method, call).await?
					}
					"com.atproto.identity" => {
						self.identity_call(method, call).await?
					}
					_ => None,
				}
			}
			None => None,
		};
		match (answered, &self.options().proxy) {
			(Some(response), _) => response.xok(),
			(None, Some(service)) if !name.starts_with("com.atproto.") => {
				self.forward(service, nsid, call).await
			}
			_ => Err(Self::no_method(name)),
		}
	}

	/// Refuse a call that would change something made as a read, which a
	/// link or an image could make for anyone.
	fn check_verb(namespace: &str, method: &str, call: &PdsCall) -> Result {
		let reads = ["get", "list", "describe", "resolve", "check", "export"]
			.iter()
			.any(|verb| method.starts_with(verb));
		let posts = call.parts.method() == &HttpMethod::Post;
		match reads == posts {
			true => Err(PdsRefusal::invalid(format!(
				"`{namespace}.{method}` is a {}",
				match reads {
					true => "GET",
					false => "POST",
				}
			))
			.with_status(StatusCode::METHOD_NOT_ALLOWED)
			.into()),
			false => OK,
		}
	}

	fn no_method(name: &str) -> BevyError {
		PdsRefusal::new(
			"MethodNotImplemented",
			format!("this host has no `{name}`"),
		)
		.with_status(StatusCode::NOT_IMPLEMENTED)
		.into()
	}

	/// Pass a call on to `service`, a did and `#fragment`, in the caller's
	/// name.
	async fn forward(
		&self,
		service: &str,
		lxm: Nsid,
		call: &PdsCall,
	) -> Result<Response> {
		let caller = self.caller(call).await?;
		self.check_service(&caller, service, &lxm)?;
		let endpoint = self.service_endpoint(service).await?;
		let query = call.parts.query_string();
		let url = match query.is_empty() {
			true => format!("{endpoint}/xrpc/{lxm}"),
			false => format!("{endpoint}/xrpc/{lxm}?{query}"),
		};
		let mut request = Request::new(*call.parts.method(), url)
			.with_header_raw(
				"authorization",
				&self.service_auth(&caller.did, service, lxm, None).await?,
			);
		for name in [
			"accept",
			"accept-language",
			"atproto-accept-labelers",
			"content-type",
			"x-bsky-topics",
		] {
			if let Some(value) = call.header(name) {
				request = request.with_header_raw(name, value);
			}
		}
		if !call.body.is_empty() {
			request = request.with_body(call.body.clone());
		}
		let mut response =
			self.outbound().send(request).await.map_err(|err| {
				match PdsRefusal::of(&err) {
					Some(_) => err,
					None => PdsRefusal::new(
						"UpstreamFailure",
						format!("`{service}` did not answer: {err}"),
					)
					.with_status(StatusCode::BAD_GATEWAY)
					.into(),
				}
			})?;
		// nothing of theirs that would speak for this host
		let kept = [
			"content-type",
			"content-language",
			"atproto-repo-rev",
			"atproto-content-labelers",
			"retry-after",
		]
		.into_iter()
		.filter_map(|name| {
			response
				.headers
				.first_raw(name)
				.map(|value| (name, value.to_string()))
		})
		.collect();
		response.headers = default();
		PdsAnswer::with_headers(response, kept)
			.with_header("x-content-type-options", "nosniff")
			.xok()
	}
}
