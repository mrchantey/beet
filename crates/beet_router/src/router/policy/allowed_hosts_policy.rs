use beet_core::prelude::*;
#[cfg(feature = "serde")]
use beet_net::prelude::*;

/// Bounds each page of the [`Router`] it is on to the hosts that page needs
/// ([`PageSources`]), which the router writes into its `Content-Security-Policy`,
/// so the browser refuses every fetch to any other: the widgets, documents and
/// layouts it shows each say what they fetch from ([`PageHosts`]).
///
/// The router's own [`AllowedHosts`], with every one declared beneath it
/// ([`AllowedHostsQuery`]), are the limit: a page served needing a host they
/// lack refuses the compile, naming what needs it, so the site's author sees
/// every host its pages reach, and one no compile saw is never answered with
/// it. They are the hosts a gateway in front of the
/// page's device enforces too, and may be a document both the site and a
/// device's declaration include, so one file names them.
///
/// The hosts are where a page's pictures, frames and requests go, and never a
/// place a script may come from: each is named over `https:`, a port other than
/// `443` written out, beside the page's own origin and `data:` or `blob:` urls. A
/// script file of another site runs by its own address, which a document names
/// and these hosts must hold, this beside them or not. A top-level navigation is
/// governed by no policy, so the policy is trusted only inside a gateway that
/// governs it.
///
/// Without a declaration it bounds nothing.
///
/// ```text
/// <Router {(AllowedHostsPolicy, AllowedHosts{hosts:["example.org", "*.cdn.example.org"]})}>
/// <Router {AllowedHostsPolicy}><Instance document="hosts.bsx"/>..</Router>
/// ```
///
/// [`Router`]: crate::prelude::Router
/// [`PageSources`]: crate::prelude::PageSources
/// [`PageHosts`]: beet_net::prelude::PageHosts
/// [`AllowedHosts`]: beet_net::prelude::AllowedHosts
/// [`AllowedHostsQuery`]: beet_net::prelude::AllowedHostsQuery
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", reflect(ServesDocuments))]
pub struct AllowedHostsPolicy;

/// The hosts declared beside the policy are the most a page it answers may
/// reach.
#[cfg(feature = "serde")]
impl ServesDocuments for AllowedHostsPolicy {
	fn served(&self) -> ServedDocuments { ServedDocuments::bounded() }
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::*;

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

	#[beet_core::test]
	async fn a_page_reaches_its_declared_hosts() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((
				Router::with_defaults(),
				AllowedHostsPolicy,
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
		PagePolicy::of_page(&mut world, root, "page").await.unwrap().xpect_eq(
			"default-src 'self' https://example.org https://*.cdn.example.org https://[::1]:8443 'unsafe-inline' data: blob:; script-src 'self' 'wasm-unsafe-eval'; object-src 'none'; base-uri 'self'",
		);
		PagePolicy::of_page(&mut world, root, "page.md")
			.await
			.xpect_none();
	}

	/// A declaration beneath the router, ie an included hosts document,
	/// counts as the router's own.
	#[beet_core::test]
	async fn a_page_reaches_the_hosts_declared_beneath_its_router() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((
				Router::with_defaults(),
				AllowedHostsPolicy,
				AllowedHosts::new([AllowedHost::new("example.org")]),
				children![
					AllowedHosts::new([AllowedHost::new(
						"cdn.example.com:8443"
					)]),
					route::exchange("page", HelloHtml),
				],
			))
			.flush();
		PagePolicy::of_page(&mut world, root, "page").await.unwrap().xpect_eq(
			"default-src 'self' https://example.org https://cdn.example.com:8443 'unsafe-inline' data: blob:; script-src 'self' 'wasm-unsafe-eval'; object-src 'none'; base-uri 'self'",
		);
	}

	#[beet_core::test]
	async fn a_page_declaring_nothing_is_not_bounded() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((Router::with_defaults(), AllowedHostsPolicy, children![
				route::exchange("page", HelloHtml)
			]))
			.flush();
		PagePolicy::of_page(&mut world, root, "page")
			.await
			.unwrap()
			.xpect_starts_with("script-src 'self'");
	}
}
