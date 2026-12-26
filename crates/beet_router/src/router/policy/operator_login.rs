//! [`OperatorLogin`]: how a browser proves it is the person running this
//! process, and [`OperatorOnly`], the route that takes nobody else.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::path::PathBuf;

/// Refuses every request its route is handled for but the [`Operator`]'s,
/// and one another site's page sent ([`SameOrigin`]), since a browser sends
/// a login's cookie along with either: a route acting as the person running
/// the process, ie one starting a program.
///
/// The command line's requests are the operator's, and a browser's where an
/// [`OperatorLogin`] above the route knows it.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn OperatorOnly(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let (request, next) = cx.take();
	SameOrigin::check(request.parts())?;
	Operator::assert(&request)?;
	next.call(request).await
}

/// The login of the person running this process: a link printed by a command
/// here ([`OperatorLink`]), opened once in a browser ([`OperatorSignIn`]),
/// which is then known by a cookie. Declared on the router whose routes it
/// is for, with those three routes beneath it.
///
/// Whoever can run a command as the operator on this machine is the operator,
/// which the machine already holds true, and nobody else can make a link. A
/// cookie is sent as the page was, so on plain `http` whoever reads the
/// network's traffic can copy it.
///
/// The file keeps a digest of each link and login and never either itself,
/// readable by its owner alone.
///
/// ```bsx
/// <Router {OperatorLogin{origin:"http://rainbow-cat:7337"}}>
/// 	<Route path="operator/link" {OperatorLink}/>
/// 	<OperatorSignIn/>
/// 	<Route path="operator/sign-out" {OperatorSignOut}/>
/// 	<Route path="deploy" {(Deploy, OperatorOnly)}/>
/// </Router>
/// ```
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(OperatorLoginMiddleware)]
pub struct OperatorLogin {
	/// The address a browser reaches the server at, which a link opens,
	/// `http://localhost` on the default port where empty.
	pub origin: SmolStr,
	/// The file holding the logins, `beet/operator.json` in the user's data
	/// directory where empty.
	pub path: SmolStr,
	/// How long a link may wait to be opened.
	pub link_lasts: Duration,
	/// How long a browser stays signed in.
	pub login_lasts: Duration,
}

impl Default for OperatorLogin {
	fn default() -> Self {
		Self {
			origin: default(),
			path: default(),
			link_lasts: Duration::from_secs(10 * 60),
			login_lasts: Duration::from_secs(30 * 24 * 60 * 60),
		}
	}
}

/// What an [`OperatorLogin`]'s file holds, a digest and the time it expires.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct OperatorLogins {
	/// The links not yet opened.
	links: Vec<LoginDigest>,
	/// The browsers signed in.
	logins: Vec<LoginDigest>,
}

/// One secret, known by its digest until it expires.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct LoginDigest {
	digest: SmolStr,
	expires: Timestamp,
}

impl LoginDigest {
	/// A new secret lasting `lasts`, and what is kept of it.
	fn mint(lasts: Duration) -> Result<(String, Self)> {
		let secret = Cid::raw(&SecureRandom::new()?.bytes::<32>()).to_string();
		let digest = Self {
			digest: Self::digest(&secret),
			expires: Timestamp::now() + lasts,
		};
		(secret, digest).xok()
	}

	fn digest(secret: &str) -> SmolStr {
		Cid::raw(secret.as_bytes()).to_string().into()
	}

	/// Whether `secret` is this one and has not expired. What is compared is
	/// a digest, so its timing says nothing of the secret.
	fn admits(&self, secret: &str) -> bool {
		self.digest == Self::digest(secret) && Timestamp::now() < self.expires
	}
}

impl OperatorLogin {
	/// The cookie a signed in browser holds.
	pub const COOKIE: &'static str = "beet_operator";

	/// The login declared at or above `route`.
	pub async fn of(route: &AsyncEntity) -> Result<Self> {
		route
			.with_state::<AncestorQuery<&Self>, _>(|entity, logins| {
				logins.get(entity).cloned()
			})
			.await?
			.map_err(|_| {
				bevyhow!("no `OperatorLogin` is declared above this route")
			})
	}

	fn file(&self) -> Result<PathBuf> {
		match self.path.is_empty() {
			true => fs_ext::data_dir()?.join("beet/operator.json"),
			false => PathBuf::from(self.path.as_str()),
		}
		.xok()
	}

	fn read(&self) -> Result<OperatorLogins> {
		let file = self.file()?;
		match fs_ext::exists(&file)? {
			true => MediaType::Json.deserialize(&fs_ext::read(file)?),
			false => OperatorLogins::default().xok(),
		}
	}

	/// Change the logins held, those expired dropped, with no other process
	/// changing them meanwhile, ie the command printing a link beside the
	/// server.
	fn change<Out>(
		&self,
		func: impl FnOnce(&mut OperatorLogins) -> Result<Out>,
	) -> Result<Out> {
		let file = self.file()?;
		let folder = file
			.parent()
			.ok_or_else(|| bevyhow!("{} is in no folder", file.display()))?;
		fs_ext::create_dir_all(folder)?;
		let _lock = fs_ext::lock_dir(folder)?;
		let mut logins = self.read()?;
		let now = Timestamp::now();
		logins.links.retain(|link| now < link.expires);
		logins.logins.retain(|login| now < login.expires);
		let out = func(&mut logins)?;
		fs_ext::write_private(&file, MediaType::Json.serialize(&logins)?)?;
		out.xok()
	}

	/// A link signing in the one browser that opens it.
	pub fn link(&self) -> Result<Url> {
		let (code, digest) = LoginDigest::mint(self.link_lasts)?;
		self.change(|logins| logins.links.push(digest).xok())?;
		let origin = match self.origin.is_empty() {
			true => format!("http://localhost:{DEFAULT_HTTP_PORT}"),
			false => self.origin.trim_end_matches('/').to_string(),
		};
		Url::parse(&format!("{origin}/{}?code={code}", OperatorSignIn::PATH))
	}

	/// Trade the `code` of a link for a login's secret, `None` where the link
	/// was opened, expired or never made.
	fn sign_in(&self, code: &str) -> Result<Option<String>> {
		// nothing is written for a code that is none, whoever sends it
		if !self.read()?.links.iter().any(|link| link.admits(code)) {
			return Ok(None);
		}
		let (secret, digest) = LoginDigest::mint(self.login_lasts)?;
		self.change(|logins| {
			let before = logins.links.len();
			logins.links.retain(|link| !link.admits(code));
			if logins.links.len() == before {
				return Ok(None);
			}
			logins.logins.push(digest);
			Some(secret).xok()
		})
	}

	/// Whether `request` holds the cookie of a login that stands.
	pub fn knows(&self, request: &RequestParts) -> Result<bool> {
		let Some(Ok(cookies)) = request.headers().get::<header::Cookie>()
		else {
			return Ok(false);
		};
		let secrets = cookies
			.iter()
			.flat_map(|cookies| cookies.split(';'))
			.filter_map(|cookie| cookie.trim().split_once('='))
			.filter(|(name, _)| *name == Self::COOKIE)
			.map(|(_, secret)| secret)
			.collect::<Vec<_>>();
		if secrets.is_empty() {
			return Ok(false);
		}
		let logins = self.read()?.logins;
		secrets
			.iter()
			.any(|secret| logins.iter().any(|login| login.admits(secret)))
			.xok()
	}

	/// The `Set-Cookie` of a login's `secret`, kept from scripts and from
	/// every other site.
	fn cookie(&self, secret: &str) -> String {
		let secure = match self.origin.starts_with("https:") {
			true => "; Secure",
			false => "",
		};
		format!(
			"{}={secret}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}{secure}",
			Self::COOKIE,
			self.login_lasts.as_secs()
		)
	}
}

/// Middleware stamping the requests of a browser signed in to the nearest
/// [`OperatorLogin`] as the [`Operator`]'s, refusing none.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn OperatorLoginMiddleware(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let caller = cx.caller.clone();
	let (request, next) = cx.take();
	let request =
		match OperatorLogin::of(&caller).await?.knows(request.parts())? {
			true => Operator::stamp(request),
			false => request,
		};
	next.call(request).await
}

/// Print a link that signs one browser in as the operator, once, and expires
/// ([`OperatorLogin`]).
///
/// ```sh
/// beet operator/link
/// ```
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(OperatorOnly, CacheHeaders = CacheHeaders::no_store())]
pub async fn OperatorLink(cx: ActionContext<RequestParts>) -> Result<Response> {
	// text whoever asks, since json's quotes would be copied with it
	let link = OperatorLogin::of(&cx.caller).await?.link()?;
	Response::ok_text(link.to_string()).xok()
}

/// Sign out every browser, and forget every link not yet opened
/// ([`OperatorLogin`]).
///
/// ```sh
/// beet operator/sign-out
/// ```
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(OperatorOnly, CacheHeaders = CacheHeaders::no_store())]
pub async fn OperatorSignOut(
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let signed_out = OperatorLogin::of(&cx.caller).await?.change(|logins| {
		let signed_out = logins.logins.len();
		*logins = default();
		signed_out.xok()
	})?;
	Response::ok_text(format!("signed out {signed_out} browsers")).xok()
}

/// Where an [`OperatorLink`] opens: a button signing the browser in, since a
/// link is also fetched by whatever previews it, which must not use it up.
/// Its path is its own rather than its scene's, since a link names it.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(
	CacheHeaders = CacheHeaders::no_store(),
	PathPartial = PathPartial::new(OperatorSignIn::PATH)
)]
pub async fn OperatorSignIn(cx: ActionContext<Request>) -> Result<Response> {
	let request = &cx.input;
	if *request.method() != HttpMethod::Post {
		return Response::from_status_body(
			StatusCode::OK,
			OperatorSignIn::PAGE,
			MediaType::Html,
		)
		.xok();
	}
	SameOrigin::check(request.parts())?;
	let login = OperatorLogin::of(&cx.caller).await?;
	let code = request.params().get("code").map(SmolStr::from);
	let secret = match code {
		Some(code) => login.sign_in(&code)?,
		None => None,
	};
	let Some(secret) = secret else {
		return Err(HttpError::new(
			StatusCode::UNAUTHORIZED,
			"this link was opened already or has expired, print another with \
			 `operator/link`",
		)
		.into());
	};
	let mut response = Response::from_status(StatusCode::SEE_OTHER);
	response
		.parts
		.headers
		.set::<header::Location>("/".to_string());
	response
		.parts
		.headers
		.set::<header::SetCookie>(vec![login.cookie(&secret)]);
	response.xok()
}

impl OperatorSignIn {
	/// Its route's path.
	pub const PATH: &'static str = "operator/sign-in";

	/// Its form posts to the address it was opened at, the code with it, and
	/// sends that address to nobody.
	const PAGE: &'static str = r#"<!DOCTYPE html>
<html lang="en">
<head>
	<meta charset="utf-8">
	<meta name="viewport" content="width=device-width">
	<meta name="referrer" content="same-origin">
	<title>Sign in</title>
</head>
<body><form method="post"><button>Sign this browser in</button></form></body>
</html>"#;
}

#[cfg(test)]
mod test {
	use super::*;

	/// A route only the operator reaches.
	#[action(exchange)]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	#[require(OperatorOnly)]
	fn Deploy(_: ActionContext<RequestParts>) -> String { "deployed".into() }

	/// A router with a login of its own, its file in `temp`.
	fn router(temp: &TempDir, login: OperatorLogin) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = world
			.spawn((
				Router,
				OperatorLogin {
					path: temp.join("operator.json").to_string().into(),
					..login
				},
				children![
					(PathPartial::new("operator/link"), OperatorLink),
					OperatorSignIn,
					(PathPartial::new("operator/sign-out"), OperatorSignOut),
					(PathPartial::new("deploy"), Deploy)
				],
			))
			.id();
		(world, router)
	}

	async fn send(
		world: &mut World,
		router: Entity,
		request: Request,
	) -> Response {
		world.entity_mut(router).exchange(request).await
	}

	/// The path and code of a link the command line asked for.
	async fn link(world: &mut World, router: Entity) -> String {
		let printed = send(
			world,
			router,
			Operator::stamp(Request::get("operator/link")),
		)
		.await
		.unwrap_str()
		.await;
		printed
			.trim()
			.split_once("7337/")
			.map(|(_, path)| path.to_string())
			.unwrap()
	}

	fn at_rainbow_cat() -> OperatorLogin {
		OperatorLogin {
			origin: "http://rainbow-cat:7337".into(),
			..default()
		}
	}

	/// The cookie `response` sets, as the browser sends it back.
	fn cookie(response: &Response) -> Option<String> {
		response
			.headers()
			.first_raw("set-cookie")
			.and_then(|cookie| cookie.split(';').next())
			.map(str::to_string)
	}

	async fn deploy(
		world: &mut World,
		router: Entity,
		cookie: &str,
	) -> StatusCode {
		let request = Request::get("deploy").with_header_raw("cookie", cookie);
		send(world, router, request).await.status()
	}

	/// A link signs one browser in once, a preview of it using nothing up,
	/// and signing out ends the login.
	#[beet_core::test]
	async fn a_link_signs_one_browser_in() {
		let temp = TempDir::new().unwrap();
		let (mut world, router) = router(&temp, at_rainbow_cat());
		deploy(&mut world, router, "beet_operator=made-up")
			.await
			.xpect_eq(StatusCode::UNAUTHORIZED);

		let link = link(&mut world, router).await;
		let preview = send(&mut world, router, Request::get(&link)).await;
		cookie(&preview).xpect_none();
		let signed_in = send(&mut world, router, Request::post(&link)).await;
		signed_in.status().xpect_eq(StatusCode::SEE_OTHER);
		let set = signed_in
			.headers()
			.first_raw("set-cookie")
			.unwrap()
			.to_string();
		set.as_str()
			.xpect_contains("HttpOnly")
			.xpect_contains("SameSite=Strict");
		let cookie = cookie(&signed_in).unwrap();
		deploy(&mut world, router, &format!("theme=dark; {cookie}"))
			.await
			.xpect_eq(StatusCode::OK);
		send(&mut world, router, Request::post(&link))
			.await
			.status()
			.xpect_eq(StatusCode::UNAUTHORIZED);

		// neither secret is in the file
		let held = fs_ext::read_to_string(temp.join("operator.json")).unwrap();
		held.contains(cookie.split_once('=').unwrap().1)
			.xpect_false();
		held.contains(link.split_once("code=").unwrap().1)
			.xpect_false();

		send(
			&mut world,
			router,
			Operator::stamp(Request::get("operator/sign-out")),
		)
		.await
		.unwrap_str()
		.await
		.xpect_contains("signed out 1");
		deploy(&mut world, router, &cookie)
			.await
			.xpect_eq(StatusCode::UNAUTHORIZED);
	}

	/// A link or a login past its time is none.
	#[beet_core::test]
	async fn links_and_logins_expire() {
		let temp = TempDir::new().unwrap();
		let (mut world, first) = router(&temp, OperatorLogin {
			link_lasts: Duration::ZERO,
			..at_rainbow_cat()
		});
		let expired = link(&mut world, first).await;
		send(&mut world, first, Request::post(&expired))
			.await
			.status()
			.xpect_eq(StatusCode::UNAUTHORIZED);

		let (mut world, second) = router(&temp, OperatorLogin {
			login_lasts: Duration::ZERO,
			..at_rainbow_cat()
		});
		let link = link(&mut world, second).await;
		let signed_in = send(&mut world, second, Request::post(&link)).await;
		let cookie = cookie(&signed_in).unwrap();
		deploy(&mut world, second, &cookie)
			.await
			.xpect_eq(StatusCode::UNAUTHORIZED);
	}

	/// Nobody but the operator makes a link or signs anyone out, and another
	/// site's page does nothing with the operator's own cookie.
	#[beet_core::test]
	async fn refuses_everyone_else() {
		let temp = TempDir::new().unwrap();
		let (mut world, router) = router(&temp, at_rainbow_cat());
		for path in ["operator/link", "operator/sign-out", "deploy"] {
			send(&mut world, router, Request::get(path))
				.await
				.status()
				.xpect_eq(StatusCode::UNAUTHORIZED);
		}
		let link = link(&mut world, router).await;
		let signed_in = send(&mut world, router, Request::post(&link)).await;
		let cookie = cookie(&signed_in).unwrap();
		send(
			&mut world,
			router,
			Request::post("deploy")
				.with_header_raw("cookie", &cookie)
				.with_header_raw("host", "rainbow-cat:7337")
				.with_header_raw("origin", "http://rainbow-cat:3000"),
		)
		.await
		.status()
		.xpect_eq(StatusCode::FORBIDDEN);
	}
}
