use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Middleware writing a page's `Content-Security-Policy` from the hosts it
/// needs ([`PagePolicy`]), so the browser refuses every fetch to any other: the
/// widgets, documents and layouts it shows each say what they fetch from
/// ([`PageHosts`]).
///
/// The router's own [`AllowedHosts`], with every one declared beneath it
/// ([`AllowedHostsQuery`]), are the limit: a page served needing a host they
/// lack refuses the compile, naming what needs it, so the site's author sees
/// every host its pages reach, and one no compile saw is never answered with
/// it. They are the hosts a gateway in front of the
/// page's device enforces too, and may be a document both the site and a
/// device's declaration include, so one file names them.
///
/// The policy bounds where a page fetches, never which script it runs: its
/// one `default-src` names the page's own origin and each host it reaches over
/// `https:`, a port other than `443` written out, and keeps inline script,
/// `eval`, wasm and `data:` or `blob:` urls allowed. A top-level navigation
/// is governed by no policy, so the policy is trusted only inside a gateway
/// that governs it.
///
/// Only `text/html` responses carry it, set-if-absent so a handler's own
/// policy wins, and without a declaration it is a pass-through.
///
/// ```text
/// <Router {(AllowedHostsPolicy, AllowedHosts{hosts:["example.org", "*.cdn.example.org"]})}>
/// <Router {AllowedHostsPolicy}><Instance document="hosts.bsx"/>..</Router>
/// ```
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", reflect(ServesDocuments))]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn AllowedHostsPolicy(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let caller = cx.caller.clone();
	let (request, next) = cx.take();
	let mut response = next.call(request).await?;
	let headers = &mut response.parts.headers;
	let is_html = headers
		.get::<header::ContentType>()
		.and_then(|result| result.ok())
		== Some(MediaType::Html);
	if !is_html || headers.get::<header::ContentSecurityPolicy>().is_some() {
		return Ok(response);
	}
	let route = caller.id();
	let reach = caller
		.world()
		.with(move |world: &mut World| {
			world.with_state::<PagePolicyQuery, _>(|policies| {
				policies.get(route)
			})
		})
		.await?;
	if let Some(reach) = reach {
		headers.set::<header::ContentSecurityPolicy>(reach.policy());
	}
	Ok(response)
}

/// The hosts declared beside the policy are the most a page it answers may
/// reach.
#[cfg(feature = "serde")]
impl ServesDocuments for AllowedHostsPolicy {
	fn served(&self) -> ServedDocuments { ServedDocuments::bounded() }
}

#[cfg(test)]
mod test {
	use super::*;

	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn HelloHtml(_cx: ActionContext<RequestParts>) -> Response {
		Response::ok_body("<p>Hello</p>", MediaType::Html)
	}

	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn HelloMarkdown(_cx: ActionContext<RequestParts>) -> Response {
		Response::ok_body("# Hello", MediaType::Markdown)
	}

	async fn policy(
		world: &mut World,
		root: Entity,
		path: &str,
	) -> Option<String> {
		world
			.entity_mut(root)
			.exchange(Request::get(path))
			.await
			.headers
			.get::<header::ContentSecurityPolicy>()
			.map(|value| value.unwrap())
	}

	#[beet_core::test]
	async fn a_page_reaches_its_declared_hosts() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((
				Router::with_defaults(),
				AllowedHostsPolicy::default(),
				AllowedHosts::new([
					AllowedHost::new("example.org"),
					AllowedHost::new("*.cdn.example.org"),
					AllowedHost::new("[::1]:8443"),
				]),
				children![
					route::exchange("page", HelloHtml),
					route::exchange("page.md", HelloMarkdown),
				],
			))
			.flush();
		policy(&mut world, root, "page").await.unwrap().xpect_eq(
			"default-src 'self' https://example.org https://*.cdn.example.org https://[::1]:8443 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval' data: blob:",
		);
		policy(&mut world, root, "page.md").await.xpect_none();
	}

	/// A declaration beneath the router, ie an included hosts document,
	/// counts as the router's own.
	#[beet_core::test]
	async fn a_page_reaches_the_hosts_declared_beneath_its_router() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((
				Router::with_defaults(),
				AllowedHostsPolicy::default(),
				AllowedHosts::new([AllowedHost::new("example.org")]),
				children![
					AllowedHosts::new([AllowedHost::new(
						"cdn.example.com:8443"
					)]),
					route::exchange("page", HelloHtml),
				],
			))
			.flush();
		policy(&mut world, root, "page").await.unwrap().xpect_eq(
			"default-src 'self' https://example.org https://cdn.example.com:8443 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval' data: blob:",
		);
	}

	#[beet_core::test]
	async fn a_page_declaring_nothing_has_no_policy() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((
				Router::with_defaults(),
				AllowedHostsPolicy::default(),
				children![route::exchange("page", HelloHtml)],
			))
			.flush();
		policy(&mut world, root, "page").await.xpect_none();
	}
}
