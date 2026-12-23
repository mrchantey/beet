use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Middleware writing a page's `Content-Security-Policy` from the
/// [`AllowedHosts`] nearest the handled route, self or ancestor, so the
/// browser refuses every fetch to a host the page did not declare: the hosts
/// a gateway in front of the page's device enforces, compiled into a policy.
///
/// The policy bounds where a page fetches, never which script it runs: its
/// one `default-src` names the page's own origin and each declared host over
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
/// ```
#[action]
#[derive(Default, Component, Reflect)]
#[reflect(Component)]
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
	let Some(hosts) = caller
		.with_state::<AncestorQuery<&AllowedHosts>, Option<AllowedHosts>>(
			|entity, query| query.get(entity).ok().cloned(),
		)
		.await?
	else {
		return Ok(response);
	};
	headers.set::<header::ContentSecurityPolicy>(policy_of(&hosts));
	Ok(response)
}

/// The `Content-Security-Policy` admitting the page's origin and `hosts`.
fn policy_of(hosts: &AllowedHosts) -> String {
	let sources = hosts
		.hosts()
		.iter()
		.flat_map(|pattern| {
			// an IPv6 literal is bracketed in a source, as in a url
			let host = match pattern.as_str().contains(':') {
				true => format!("[{}]", pattern.as_str()),
				false => pattern.to_string(),
			};
			hosts.ports().iter().map(move |port| match port {
				443 => format!(" https://{host}"),
				port => format!(" https://{host}:{port}"),
			})
		})
		.collect::<String>();
	format!(
		"default-src 'self'{sources} 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval' data: blob:"
	)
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
					HostPattern::new("example.org"),
					HostPattern::new("*.cdn.example.org"),
					HostPattern::new("::1"),
				])
				.with_ports(AllowedPorts(vec![443, 8443])),
				children![
					route::exchange("page", HelloHtml),
					route::exchange("page.md", HelloMarkdown),
				],
			))
			.flush();
		policy(&mut world, root, "page").await.unwrap().xpect_eq(
			"default-src 'self' https://example.org https://example.org:8443 https://*.cdn.example.org https://*.cdn.example.org:8443 https://[::1] https://[::1]:8443 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval' data: blob:",
		);
		policy(&mut world, root, "page.md").await.xpect_none();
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
