use crate::prelude::*;
use beet_core::prelude::*;

/// A one-shot receiver for an authorization redirect (RFC 8252's loopback
/// redirect): beet's own [`HttpServer`] on `127.0.0.1` at an ephemeral or
/// fixed port, answering its [`RedirectShape`]'s path with a page saying the
/// tab may close and handing the code to [`wait`](Self::wait). The server is spawned
/// in the caller's world and despawned shortly after the code arrives, once
/// the browser has its page.
pub struct LoopbackRedirect {
	server: AsyncEntity,
	port: u16,
	shape: RedirectShape,
	answers: async_channel::Receiver<AuthorizationAnswer>,
}

impl LoopbackRedirect {
	/// How long the server lingers after the redirect, for its page.
	const LINGER: Duration = Duration::from_secs(1);

	/// Listen in `world` for one redirect, at an OS-assigned port.
	pub async fn open(world: &AsyncWorld) -> Result<Self> {
		Self::open_shaped(world, &default()).await
	}

	/// Listen in `world` for one redirect at a fixed `port`, for a provider
	/// that only accepts the exact redirect uri registered with it, ie
	/// `http://127.0.0.1:8787/oauth/callback`.
	pub async fn open_at(world: &AsyncWorld, port: u16) -> Result<Self> {
		Self::open_shaped(world, &RedirectShape {
			port: Some(port),
			..default()
		})
		.await
	}

	/// Listen in `world` for one redirect to the address `shape` describes, at
	/// an OS-assigned port where it names none.
	///
	/// # Errors
	/// Errors for a [`LoopbackHost::Hosted`], which is not this machine.
	pub async fn open_shaped(
		world: &AsyncWorld,
		shape: &RedirectShape,
	) -> Result<Self> {
		if let LoopbackHost::Hosted(host) = &shape.host {
			bevybail!(
				"nothing here listens at `{host}`: sign in by pasting the \
				 address the browser lands on"
			);
		}
		let (server, on_spawn) = HttpServer::bind_loopback_at(
			shape.port.unwrap_or_default(),
			HttpServer::start_mini_on,
		)?;
		let port = server.port.unwrap_or_default();
		let path = Url::from(shape.uri(port)).path().clone();
		let (send, answers) = async_channel::bounded(1);
		let server = world
			.spawn((server, on_spawn, children![exchange_ext::handler(
				move |cx| {
					let request = cx.take();
					if request.path() != &path {
						return Response::from_status(StatusCode::NOT_FOUND);
					}
					let answer =
						AuthorizationAnswer::read(request.url().params());
					let page = match answer.error.is_some() {
						true => {
							"The sign in was refused. You can close this tab."
						}
						false => "Signed in. You can close this tab.",
					};
					send.try_send(answer).ok();
					Response::ok_text(page)
				}
			)]))
			.await;
		Self {
			server,
			port,
			shape: shape.clone(),
			answers,
		}
		.xok()
	}

	/// The redirect uri to register and to name in the authorization url.
	pub fn redirect_uri(&self) -> String { self.shape.uri(self.port) }

	/// The port the receiver listens on.
	pub fn port(&self) -> u16 { self.port }

	/// The authorization code the redirect carried, its state checked
	/// against `state`; the receiver closes either way.
	pub async fn wait(self, state: &OAuthState) -> Result<AuthorizationCode> {
		let answer = self.answers.recv().await;
		// the code arrives as the page is written, so the server outlives
		// this call by a moment rather than cutting the browser off
		let server = self.server.clone();
		async_ext::spawn(async move {
			time_ext::sleep(Self::LINGER).await;
			server.despawn().await.ok();
		})
		.detach();
		answer
			.map_err(|_| bevyhow!("the redirect receiver closed"))?
			.into_code(state)
	}
}

#[cfg(all(test, feature = "ureq"))]
mod test {
	use super::*;

	/// The redirect's code is handed over once its state checks, the browser
	/// answered a closing page.
	#[beet_core::test]
	async fn receives_one_redirect() {
		let receiver = LoopbackRedirect::open(&crate::oauth::threaded_world())
			.await
			.unwrap();
		let state = OAuthState::new().unwrap();
		let uri = format!(
			"{}?code=abc&state={}",
			receiver.redirect_uri(),
			state.as_str()
		);
		let browser = async move {
			time_ext::sleep_millis(50).await;
			Request::get(uri)
				.send()
				.await
				.unwrap()
				.text()
				.await
				.unwrap()
		};
		let (code, page) =
			futures_lite::future::zip(receiver.wait(&state), browser).await;
		code.unwrap().code.as_str().xpect_eq("abc");
		page.xpect_contains("close this tab");
	}

	/// A fixed port is the one the redirect uri names, and a second
	/// receiver on it is refused while the first listens.
	#[beet_core::test]
	async fn listens_at_a_fixed_port() {
		let world = crate::oauth::threaded_world();
		let port = HttpServer::free_port().unwrap();
		let receiver = LoopbackRedirect::open_at(&world, port).await.unwrap();
		receiver
			.redirect_uri()
			.xpect_eq(format!("http://127.0.0.1:{port}/oauth/callback"));
		LoopbackRedirect::open_at(&world, port)
			.await
			.is_err()
			.xpect_true();
	}

	/// A shape's host and path are the ones registered, and only its path
	/// answers.
	#[beet_core::test]
	async fn listens_at_a_shape() {
		let receiver = LoopbackRedirect::open_shaped(
			&crate::oauth::threaded_world(),
			&RedirectShape {
				host: LoopbackHost::Localhost,
				port: None,
				path: "/beetmania".into(),
			},
		)
		.await
		.unwrap();
		let port = receiver.port();
		receiver
			.redirect_uri()
			.xpect_eq(format!("http://localhost:{port}/beetmania"));
		let state = OAuthState::new().unwrap();
		let get = |path: String| async move {
			Request::get(format!("http://127.0.0.1:{port}{path}"))
				.send()
				.await
				.unwrap()
				.status()
		};
		get("/oauth/callback?code=abc".into())
			.await
			.xpect_eq(StatusCode::NOT_FOUND);
		get(format!(
			"/beetmania?code=abc&realmId=42&state={}",
			state.as_str()
		))
		.await
		.xpect_eq(StatusCode::OK);
		receiver.wait(&state).await.unwrap().params["realmId"]
			.as_str()
			.xpect_eq("42");
	}
}
