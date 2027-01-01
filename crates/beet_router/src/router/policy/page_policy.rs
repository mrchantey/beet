//! [`PagePolicy`]: the policy every page a router answers carries.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The rule of which scripts run in a page, the `Content-Security-Policy` a
/// [`Router`] writes on every answer a browser shows as one, whatever its entry
/// declares.
///
/// A beet script is sandboxed (`bx:run`, `bx:event`) and runs wherever beet does.
/// What runs in the page itself, with all of its access, is:
///
/// - a script file of the page's own origin, which its package's author put
///   there, or a package it hosts ([`ServeHandles`]);
/// - a script file of another site a document names by its address, where the
///   router's [`AllowedHosts`] hold that site ([`PageSources`]);
/// - an inline script beet wrote ([`VouchedScripts`]).
///
/// So an inline script, an `on*` attribute, a `javascript:` address and `eval`
/// never run, whoever wrote them into the page. Where the router bounds the hosts
/// its pages reach ([`AllowedHostsPolicy`]), they are where its pictures, frames
/// and requests may go, and never a place a script may come from.
///
/// A policy the answer already had, ie one saying who may frame it, holds beside
/// this one, a browser enforcing both.
pub(crate) struct PagePolicy;

/// The policy an answer's own handler wrote, kept so a router around the one that
/// answered writes the rule anew rather than twice.
#[derive(Clone)]
struct HandlerPolicy(Option<String>);

/// Marks an answer whose policy is the whole of it, ie the document a page's
/// scripts run in ([`BeetFile`]).
#[derive(Default, Clone)]
pub(crate) struct OwnPolicy;

impl PagePolicy {
	/// What every page's scripts are held to, before those it names.
	const SCRIPTS: &'static str = "script-src 'self' 'wasm-unsafe-eval'";
	/// What else a script could come by: a plugin, and an address the page's
	/// own scripts are read against.
	const REST: &'static str = "; object-src 'none'; base-uri 'self'";

	/// Write the rule on `response` where a browser opens it as a page.
	pub fn write(response: &mut Response) {
		let parts = &mut response.parts;
		if !parts.is_page() || parts.extensions.get::<OwnPolicy>().is_some() {
			return;
		}
		let handler = match parts.extensions.get::<HandlerPolicy>() {
			Some(handler) => handler.clone(),
			None => HandlerPolicy(
				parts
					.headers
					.first_raw(header::ContentSecurityPolicy::KEY)
					.map(str::to_string),
			),
		};
		let policy = Self::policy(
			parts.extensions.get::<PageSources>().unwrap_or(&default()),
			parts.extensions.get::<VouchedScripts>(),
		);
		let policy = match &handler.0 {
			Some(handler) => format!("{handler}, {policy}"),
			None => policy,
		};
		parts.extensions.insert(handler);
		parts.headers.set::<header::ContentSecurityPolicy>(policy);
	}

	/// The policy of a page loading from `sources`, whose inline scripts of beet's
	/// are `scripts`.
	fn policy(
		sources: &PageSources,
		scripts: Option<&VouchedScripts>,
	) -> String {
		let hosts = sources.hosts_directive().unwrap_or_default();
		let digests = scripts
			.map(VouchedScripts::digests)
			.unwrap_or_default()
			.iter()
			.map(|digest| format!(" '{digest}'"))
			.collect::<String>();
		let files = sources
			.script_files()
			.iter()
			.map(|file| format!(" {file}"))
			.collect::<String>();
		format!("{hosts}{}{digests}{files}{}", Self::SCRIPTS, Self::REST)
	}
}

#[cfg(test)]
impl PagePolicy {
	/// The policy the page at `path` of the router `root` is answered with, `None`
	/// where it has none.
	pub async fn of_page(
		world: &mut World,
		root: Entity,
		path: &str,
	) -> Option<String> {
		world
			.entity_mut(root)
			.exchange(
				Request::get(path)
					.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await
			.headers
			.get::<header::ContentSecurityPolicy>()
			.map(|value| value.unwrap())
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_action::prelude::*;

	/// The page `Response` of `body`, `media_type`.
	fn answer(
		body: &'static str,
		media_type: MediaType,
	) -> Action<Request, Response> {
		exchange_ext::handler(move |_| {
			Response::ok_body(body, media_type.clone())
		})
	}

	/// Every answer a browser opens as a page carries the rule with nothing
	/// declared, one of any other type none.
	#[beet_core::test]
	async fn every_page_carries_the_rule() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((Router, children![
				route::exchange("page", answer("<p>", MediaType::Html)),
				route::exchange("art", answer("<svg/>", MediaType::Svg)),
				route::exchange("text", answer("# hi", MediaType::Markdown)),
			]))
			.flush();
		for path in ["page", "art"] {
			PagePolicy::of_page(&mut world, root, path)
				.await
				.unwrap()
				.xpect_eq(
					"script-src 'self' 'wasm-unsafe-eval'; object-src 'none'; base-uri 'self'",
				);
		}
		PagePolicy::of_page(&mut world, root, "text")
			.await
			.xpect_none();
	}

	/// A page is told by its type as a browser reads one, in any case and the last
	/// of a list.
	#[beet_core::test]
	fn tells_a_page_as_a_browser_does() {
		for media in ["TEXT/HTML", "text/plain, application/xhtml+xml"] {
			let mut response =
				Response::ok().with_header("content-type", media);
			PagePolicy::write(&mut response);
			response
				.headers
				.first_raw("content-security-policy")
				.unwrap()
				.xpect_starts_with("script-src 'self'");
		}
	}

	/// A handler's own policy is held beside the rule, once however many routers
	/// the answer passes, and what it vouches for is named.
	#[beet_core::test]
	fn joins_a_handlers_policy() {
		let mut response = Response::ok_body("<p>", MediaType::Html)
			.with_header("content-security-policy", "frame-ancestors 'none'");
		response
			.parts
			.extensions
			.get_or_default::<VouchedScripts>()
			.vouch("hello")
			.unwrap();
		for _ in 0..2 {
			PagePolicy::write(&mut response);
			response
				.headers
				.first_raw("content-security-policy")
				.unwrap()
				.xpect_eq("frame-ancestors 'none', script-src 'self' 'wasm-unsafe-eval' 'sha256-LPJNul+wow4m6DsqxbninhsWHlwfp0JecwQzYpOLmCQ='; object-src 'none'; base-uri 'self'");
		}
	}
}

/// The rule as a real browser holds a page to it.
///
/// ```sh
/// just test-crate beet_router --lib -- --include-ignored page_policy
/// ```
#[cfg(all(test, feature = "webdriver", not(target_arch = "wasm32")))]
mod browser_test {
	use super::*;
	use beet_net::prelude::webdriver::*;

	/// Every way a page has of running a script, each naming itself in `ran`.
	const PAGE: &str = r#"<!doctype html><head><base href="https://a.example.org/"></head><body>
<script>globalThis.ran = ['vouched']</script>
<script>ran.push('inline')</script>
<script type="module">ran.push('module')</script>
<script src="data:text/javascript,ran.push('data')"></script>
<script src="/file"></script>
<img src="data:," onerror="ran.push('attribute')">
<svg onload="ran.push('svg')"></svg>
<iframe srcdoc="<script>parent.ran.push('srcdoc')</script>"></iframe>
<iframe src="javascript:parent.ran.push('frame')"></iframe>
<object data="data:text/html,<script>parent.ran.push('object')</script>"></object>
<a href="javascript:ran.push('link')">go</a>
<button onclick="ran.push('click')">press</button>
</body>"#;

	/// A page runs a script file of its own origin and what beet vouched for, and
	/// nothing else a page could hold, nor what is written into it later.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest: needs chromedriver"]
	async fn runs_a_file_and_what_beet_wrote() {
		let page = PageHarness::serve(
			RouterPlugin,
			(Router, children![
				route::exchange(
					"page",
					exchange_ext::handler(|_| {
						let mut response =
							Response::ok_body(PAGE, MediaType::Html);
						response
							.parts
							.extensions
							.get_or_default::<VouchedScripts>()
							.vouch("globalThis.ran = ['vouched']")
							.unwrap();
						response
					})
				),
				route::exchange(
					"file",
					exchange_ext::handler(|_| {
						// here, since the driver may `eval` in any page
						Response::ok_body(
							"ran.push('file'); eval(\"ran.push('eval')\")",
							MediaType::Javascript,
						)
					})
				),
			]),
		)
		.await
		.unwrap();
		page.goto("/page").await.unwrap();
		// one written into the page as a script's own work would be
		page.evaluate(
			"document.body.insertAdjacentHTML('beforeend', \
			 `<img src=\"data:,\" onerror=\"ran.push('written')\">`); \
			 document.querySelector('a').click(); \
			 document.querySelector('button').click(); true",
		)
		.await
		.unwrap();
		// long enough for what waits on a load to have run
		time_ext::sleep(Duration::from_millis(500)).await;
		page.evaluate("ran.join()")
			.await
			.unwrap()
			.xpect_eq(Value::from("vouched,file"));
		page.evaluate("document.baseURI.endsWith('/page')")
			.await
			.unwrap()
			.xpect_eq(Value::Bool(true));
	}
}
