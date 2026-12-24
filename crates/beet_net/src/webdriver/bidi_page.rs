use super::*;
use crate::prelude::*;
use base64::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::futures_lite::future;
use beet_core::exports::futures_lite::stream;
use beet_core::prelude::*;
use bevy::input::keyboard::Key;
use bevy::math::UVec2;
use bytes::Bytes;
use std::collections::VecDeque;

/// A [`PageProvider`] over one top-level browsing context of a WebDriver BiDi
/// [`Session`], ie a tab. It has every [`PageAbility`], [`Realm::Beet`] being a
/// BiDi sandbox.
#[derive(Debug, Clone, Get)]
pub struct BidiPage {
	/// The session it is driven through.
	session: Session,
	/// The browsing context.
	context: SmolStr,
}

impl BidiPage {
	/// The sandbox [`Realm::Beet`] names.
	const SANDBOX: &'static str = "beet";

	/// The page of a browsing context.
	pub fn new(session: Session, context: impl Into<SmolStr>) -> Self {
		Self {
			session,
			context: context.into(),
		}
	}

	/// The first top-level browsing context of a session.
	pub async fn first(session: Session) -> Result<Self> {
		let contexts = session
			.command("browsingContext.getTree", value!({"maxDepth": 0}))
			.await?;
		let context = contexts["result"]["contexts"]
			.as_list()
			.ok()
			.and_then(|contexts| contexts.first())
			.and_then(|context| context["context"].as_str().ok())
			.ok_or_else(|| bevyhow!("no top-level context discovered"))?;
		Self::new(session.clone(), context).xok()
	}

	/// Send a command that acts on the page's document, a transient refusal
	/// answered as a [`BrowserError::Stale`].
	async fn command(&self, method: &str, params: Value) -> Result<Value> {
		self.session
			.command(method, params)
			.await
			.map_err(|err| match err.downcast_ref::<BiDiError>() {
				Some(bidi) if bidi.is_transient() => {
					BrowserError::Stale(bidi.to_string().into()).into()
				}
				_ => err,
			})
	}

	/// The script target of `realm` in this page.
	fn target(&self, realm: Realm) -> Value {
		match realm {
			Realm::Page => value!({ "context": &self.context }),
			Realm::Beet => {
				value!({ "context": &self.context, "sandbox": Self::SANDBOX })
			}
		}
	}

	/// What a script answered in BiDi's encoding, its exception an error
	/// carrying the text.
	fn script_result(response: &Value) -> Result<Value> {
		let result = &response["result"];
		if result["type"].as_str().ok() == Some("exception") {
			bevybail!(
				"script threw: {}",
				result["exceptionDetails"]["text"]
					.as_str()
					.unwrap_or("unknown script exception")
			);
		}
		result
			.get("result")
			.cloned()
			.ok_or_else(|| bevyhow!("script result missing"))
	}

	/// Call `function` with arguments already in BiDi's encoding, answering in
	/// it too.
	async fn call_encoded(
		&self,
		realm: Realm,
		function: &str,
		this: Option<Value>,
		args: Vec<Value>,
	) -> Result<Value> {
		let mut params = value!({
			"functionDeclaration": function,
			"arguments": args,
			"target": self.target(realm),
			"awaitPromise": true,
			"resultOwnership": "none",
			"serializationOptions": { "maxObjectDepth": 64 }
		});
		if let Some(this) = this {
			params.insert("this", this)?;
		}
		self.command("script.callFunction", params)
			.await?
			.xmap(|response| Self::script_result(&response))
	}

	/// The nodes matching `locator` now.
	async fn locate_nodes(
		&self,
		locator: &Locator,
		within: Option<&NodeRef>,
		limit: Option<u32>,
	) -> Result<Vec<NodeRef>> {
		let locator = match locator {
			Locator::Css(value) => value!({"type": "css", "value": value}),
			// not every browser has the protocol's own
			Locator::Text(text) => {
				return self.locate_text(text, within, limit).await;
			}
			Locator::Role { role, name } => {
				let mut value = value!({ "role": role });
				if let Some(name) = name {
					value.insert("name", name)?;
				}
				value!({"type": "accessibility", "value": value})
			}
		};
		let mut params = value!({
			"context": &self.context,
			"locator": locator,
		});
		if let Some(limit) = limit {
			params.insert("maxNodeCount", limit)?;
		}
		if let Some(within) = within {
			params.insert("startNodes", value!([shared_ref(within)]))?;
		}
		let located =
			self.command("browsingContext.locateNodes", params).await?;
		Self::node_refs(&located["result"]["nodes"])
	}

	/// The nodes of [`Locator::Text`].
	async fn locate_text(
		&self,
		text: &str,
		within: Option<&NodeRef>,
		limit: Option<u32>,
	) -> Result<Vec<NodeRef>> {
		let located = self
			.call_encoded(Realm::Beet, Locator::FIND_TEXT.source(), None, vec![
				value!({"type": "string", "value": text}),
				within
					.map(shared_ref)
					.unwrap_or_else(|| value!({"type": "null"})),
				value!({"type": "number", "value": limit.unwrap_or(u32::MAX)}),
			])
			.await?;
		Self::node_refs(&located["value"])
	}

	/// The references of a list of nodes the protocol answered.
	fn node_refs(nodes: &Value) -> Result<Vec<NodeRef>> {
		nodes
			.as_list()
			.map_err(|_| bevyhow!("expected a list of nodes"))?
			.iter()
			.map(|node| {
				node["sharedId"]
					.as_str()
					.map(NodeRef::new)
					.map_err(|_| bevyhow!("a located node carries no sharedId"))
			})
			.collect()
	}

	/// The `textContent` of every node matching `locator` now.
	async fn locate_texts(
		&self,
		locator: &Locator,
	) -> Result<Vec<(NodeRef, String)>> {
		let nodes = self.locate_nodes(locator, None, None).await?;
		if nodes.is_empty() {
			return Ok(default());
		}
		let texts = self
			.call_encoded(
				Realm::Beet,
				"function(...nodes){ return nodes.map(node => node.textContent); }",
				None,
				nodes.iter().map(shared_ref).collect(),
			)
			.await?
			.xmap(|texts| bidi_value::to_json(&texts));
		nodes
			.into_iter()
			.zip(
				texts
					.as_list()?
					.iter()
					.map(|text| text.as_str().unwrap_or_default().to_string()),
			)
			.collect::<Vec<_>>()
			.xok()
	}

	/// Send one input source's actions.
	async fn perform(&self, source: &str, actions: Vec<Value>) -> Result {
		self.command(
			"input.performActions",
			value!({
				"context": &self.context,
				"actions": [{
					"type": source,
					"id": format!("beet {source}"),
					"actions": actions,
				}],
			}),
		)
		.await?;
		Ok(())
	}

	/// The base64 payload `method` answers, decoded.
	async fn capture(&self, method: &str, params: Value) -> Result<Bytes> {
		self.session.command(method, params).await?["result"]["data"]
			.as_str()
			.map_err(|_| bevyhow!("`{method}` answered no data"))?
			.xmap(|data| BASE64_STANDARD.decode(data))?
			.xmap(Bytes::from)
			.xok()
	}
}

/// The `SharedReference` naming `node`.
fn shared_ref(node: &NodeRef) -> Value { value!({ "sharedId": node.as_str() }) }

impl PageProvider for BidiPage {
	fn box_clone(&self) -> Box<dyn PageProvider> { Box::new(self.clone()) }

	fn id(&self) -> SmolStr { "webdriver".into() }

	fn describe(&self) -> String {
		format!("a WebDriver page, context {}", self.context)
	}

	fn supports(&self, _ability: PageAbility) -> bool { true }

	fn navigate(&self, url: &Url) -> SendBoxedFuture<Result> {
		let (this, url) = (self.clone(), url.to_string());
		Box::pin(async move {
			this.session
				.command(
					"browsingContext.navigate",
					value!({
						"context": &this.context,
						"url": &url,
						"wait": "complete"
					}),
				)
				.await
				.map_err(|err| {
					bevyhow!(
						"navigate to {url} failed, is it a valid url?\n {err}"
					)
				})?;
			Ok(())
		})
	}

	fn locate(
		&self,
		locator: Locator,
		within: Option<NodeRef>,
		limit: Option<u32>,
	) -> SendBoxedFuture<Result<Vec<NodeRef>>> {
		let this = self.clone();
		Box::pin(async move {
			this.locate_nodes(&locator, within.as_ref(), limit).await
		})
	}

	fn call(
		&self,
		realm: Realm,
		function: PageFunction,
		this: Option<NodeRef>,
		args: Vec<Value>,
	) -> SendBoxedFuture<Result<Value>> {
		let page = self.clone();
		Box::pin(async move {
			page.call_encoded(
				realm,
				function.source(),
				this.as_ref().map(shared_ref),
				args.iter().map(bidi_value::from_json).collect(),
			)
			.await?
			.xmap(|answer| bidi_value::to_json(&answer))
			.xok()
		})
	}

	fn evaluate(
		&self,
		realm: Realm,
		script: SmolStr,
	) -> SendBoxedFuture<Result<Value>> {
		let this = self.clone();
		Box::pin(async move {
			this.command(
				"script.evaluate",
				value!({
					"expression": script,
					"target": this.target(realm),
					"awaitPromise": true,
					"resultOwnership": "none",
					"serializationOptions": { "maxObjectDepth": 64 }
				}),
			)
			.await?
			.xmap(|response| Self::script_result(&response))?
			.xmap(|answer| bidi_value::to_json(&answer))
			.xok()
		})
	}

	fn input(&self, actions: Vec<InputAction>) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			// a command's sources act at once, so each run of one goes alone
			let mut runs = Vec::<(&str, Vec<Value>)>::new();
			for action in actions {
				let (source, action) = encode_action(action)?;
				match runs.last_mut() {
					Some((last, run)) if *last == source => run.push(action),
					_ => runs.push((source, vec![action])),
				}
			}
			for (source, run) in runs {
				this.perform(source, run).await?;
			}
			Ok(())
		})
	}

	fn watch(&self, locator: Locator) -> SendBoxedFuture<Result<PageChanges>> {
		let this = self.clone();
		Box::pin(async move {
			BidiWatch::start(this, locator).await?.into_changes().xok()
		})
	}

	fn screenshot(
		&self,
		options: ScreenshotOptions,
	) -> SendBoxedFuture<Result<Bytes>> {
		let this = self.clone();
		Box::pin(async move {
			let mut params = value!({
				"context": &this.context,
				"origin": match options.origin {
					ScreenshotOrigin::Viewport => "viewport",
					ScreenshotOrigin::Document => "document",
				},
				"format": { "type": "image/png" },
			});
			if let Some(clip) = options.clip {
				params.insert(
					"clip",
					value!({
						"type": "box",
						"x": clip.min.x,
						"y": clip.min.y,
						"width": clip.width(),
						"height": clip.height(),
					}),
				)?;
			}
			this.capture("browsingContext.captureScreenshot", params)
				.await
		})
	}

	fn export_pdf(
		&self,
		options: PdfOptions,
	) -> SendBoxedFuture<Result<Bytes>> {
		let this = self.clone();
		Box::pin(async move {
			this.capture(
				"browsingContext.print",
				value!({
					"context": &this.context,
					"background": options.background,
					"margin": {
						"top": options.margin.top,
						"bottom": options.margin.bottom,
						"left": options.margin.left,
						"right": options.margin.right
					},
					"orientation": match options.orientation {
						PdfOrientation::Portrait => "portrait",
						PdfOrientation::Landscape => "landscape",
					},
					"page": {
						"width": options.page_size.width,
						"height": options.page_size.height
					},
					"pageRanges": Value::new_list(options.page_ranges.iter()),
					"scale": options.scale,
					"shrinkToFit": options.shrink_to_fit
				}),
			)
			.await
		})
	}

	// unfiltered: a filter by domain is an exact match and misses a cookie set
	// on a parent domain
	fn cookies(&self) -> SendBoxedFuture<Result<Vec<Cookie>>> {
		let session = self.session.clone();
		Box::pin(async move {
			session.command("storage.getCookies", value!({})).await?["result"]
				["cookies"]
				.as_list()
				.map_err(|_| {
					bevyhow!("storage.getCookies: cookies array missing")
				})?
				.iter()
				.filter_map(parse_cookie)
				.collect::<Vec<_>>()
				.xok()
		})
	}

	fn set_viewport(&self, size: UVec2) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.session
				.command(
					"browsingContext.setViewport",
					value!({
						"context": &this.context,
						"viewport": { "width": size.x, "height": size.y }
					}),
				)
				.await?;
			Ok(())
		})
	}
}

/// The input source an action belongs to, and the action in BiDi's encoding.
fn encode_action(action: InputAction) -> Result<(&'static str, Value)> {
	match action {
		InputAction::MovePointer(node) => (
			"pointer",
			value!({
				"type": "pointerMove",
				"x": 0,
				"y": 0,
				"origin": {"type": "element", "element": shared_ref(&node)},
			}),
		),
		InputAction::PressPointer => {
			("pointer", value!({"type": "pointerDown", "button": 0}))
		}
		InputAction::ReleasePointer => {
			("pointer", value!({"type": "pointerUp", "button": 0}))
		}
		InputAction::PressKey(key) => (
			"key",
			value!({"type": "keyDown", "value": key_value(&key)?}),
		),
		InputAction::ReleaseKey(key) => {
			("key", value!({"type": "keyUp", "value": key_value(&key)?}))
		}
	}
	.xok()
}

/// The WebDriver codepoint for a logical [`Key`], see
/// <https://www.w3.org/TR/webdriver2/#keyboard-actions>. Characters pass
/// through literally; keys with no WebDriver encoding error.
fn key_value(key: &Key) -> Result<String> {
	match key {
		Key::Character(text) => text.to_string(),
		Key::Space => " ".to_string(),
		Key::Backspace => "\u{E003}".to_string(),
		Key::Tab => "\u{E004}".to_string(),
		Key::Enter => "\u{E007}".to_string(),
		Key::Shift => "\u{E008}".to_string(),
		Key::Control => "\u{E009}".to_string(),
		Key::Alt => "\u{E00A}".to_string(),
		Key::Escape => "\u{E00C}".to_string(),
		Key::PageUp => "\u{E00E}".to_string(),
		Key::PageDown => "\u{E00F}".to_string(),
		Key::End => "\u{E010}".to_string(),
		Key::Home => "\u{E011}".to_string(),
		Key::ArrowLeft => "\u{E012}".to_string(),
		Key::ArrowUp => "\u{E013}".to_string(),
		Key::ArrowRight => "\u{E014}".to_string(),
		Key::ArrowDown => "\u{E015}".to_string(),
		Key::Delete => "\u{E017}".to_string(),
		other => bevybail!("key has no webdriver encoding: {other:?}"),
	}
	.xok()
}

/// One entry of `storage.getCookies`' `cookies` array; `None` for a shape this
/// does not read (a base64 value), with a warning.
fn parse_cookie(entry: &Value) -> Option<Cookie> {
	let field = |name: &str| entry[name].as_str().ok();
	let value = entry.get("value")?;
	if value["type"].as_str().ok() != Some("string") {
		warn!(
			"cookie `{}` has a non-string value, skipping",
			field("name").unwrap_or("?")
		);
		return None;
	}
	let mut cookie = Cookie::new(
		field("name")?,
		value["value"].as_str().ok()?,
		field("domain")?.trim_start_matches('.'),
	);
	cookie.path = field("path").unwrap_or("/").into();
	cookie.http_only = entry["httpOnly"].as_bool().unwrap_or(false);
	cookie.secure = entry["secure"].as_bool().unwrap_or(false);
	Some(cookie)
}

/// One [`PageProvider::watch`]: a mutation observer in [`Realm::Beet`] of every
/// document the page holds, telling when to look again. Dropped, it takes the
/// observer away.
struct BidiWatch {
	page: BidiPage,
	locator: Locator,
	/// The BiDi channel the observer tells through, naming it in the sandbox.
	channel: String,
	/// The preload script observing each later document.
	script: SmolStr,
	/// Every `script.message` of the session.
	messages: async_channel::Receiver<Value>,
	/// Every `browsingContext.contextDestroyed` of the session.
	destroyed: async_channel::Receiver<Value>,
	watched: WatchedNodes,
	pending: VecDeque<PageChange>,
}

impl BidiWatch {
	/// Observe the page, and look at it once.
	async fn start(page: BidiPage, locator: Locator) -> Result<Self> {
		// a bad locator fails here rather than in the stream
		page.locate_nodes(&locator, None, Some(1)).await?;
		let session = page.session.clone();
		let messages = session.events("script.message");
		let destroyed = session.events("browsingContext.contextDestroyed");
		session
			.subscribe(
				&["script.message", "browsingContext.contextDestroyed"],
				None,
			)
			.await?;
		let channel = format!("beet-watch-{}", session.next_id());
		let argument = value!({
			"type": "channel",
			"value": { "channel": &channel, "ownership": "none" }
		});
		// every document from now on, then the one there now, which the
		// function observes once however often it is called
		let observe = Self::OBSERVE.replace("CHANNEL", &channel);
		let script = session
			.command(
				"script.addPreloadScript",
				value!({
					"functionDeclaration": &observe,
					"arguments": [argument.clone()],
					"contexts": [&page.context],
					"sandbox": BidiPage::SANDBOX,
				}),
			)
			.await?["result"]["script"]
			.as_str()?
			.into();
		let watch = Self {
			page,
			locator,
			channel,
			script,
			messages,
			destroyed,
			watched: default(),
			pending: default(),
		};
		match watch
			.page
			.call_encoded(Realm::Beet, &observe, None, vec![argument])
			.await
		{
			// the page left meanwhile, so the preload script has it
			Err(err) if !BrowserError::is_stale(&err) => Err(err),
			_ => Ok(watch),
		}
	}

	/// Tells the channel of any change to the document, a burst told once.
	const OBSERVE: &'static str = "function(tell){
		const watches = (globalThis.beetWatches ??= new Map());
		if (watches.has('CHANNEL')) return;
		let told = false;
		const observer = new MutationObserver(() => {
			if (told) return;
			told = true;
			setTimeout(() => { told = false; tell(null); }, 20);
		});
		observer.observe(document, {
			subtree: true, childList: true, characterData: true, attributes: true,
		});
		watches.set('CHANNEL', observer);
		tell(null);
	}";

	/// Wait until the page has something new to look at, `false` once it has
	/// closed.
	async fn changed(&self) -> bool {
		let told = async {
			while let Ok(message) = self.messages.recv().await {
				if message["params"]["channel"].as_str().ok()
					== Some(self.channel.as_str())
				{
					return true;
				}
			}
			false
		};
		future::or(self.closed(), told).await
	}

	/// Resolve `false` once the page has closed.
	async fn closed(&self) -> bool {
		while let Ok(event) = self.destroyed.recv().await {
			if event["params"]["context"].as_str().ok()
				== Some(self.page.context.as_str())
			{
				break;
			}
		}
		false
	}

	/// The changes, each look waiting for the page to say it changed.
	fn into_changes(self) -> PageChanges {
		Box::pin(stream::unfold(Some(self), |watch| async move {
			let mut watch = watch?;
			loop {
				if let Some(change) = watch.pending.pop_front() {
					return Some((Ok(change), Some(watch)));
				}
				if !watch.changed().await {
					return None;
				}
				loop {
					match watch.page.locate_texts(&watch.locator).await {
						Ok(seen) => {
							watch.pending = watch.watched.look(seen).into();
							break;
						}
						// mid-navigation: look again unless it closed
						Err(err) if BrowserError::is_stale(&err) => {
							let waited = async {
								time_ext::sleep(poll_ext::DEFAULT_INTERVAL)
									.await;
								true
							};
							if !future::or(watch.closed(), waited).await {
								return None;
							}
						}
						Err(err) => return Some((Err(err), None)),
					}
				}
			}
		}))
	}
}

impl Drop for BidiWatch {
	fn drop(&mut self) {
		let session = &self.page.session;
		session.notify(
			"script.removePreloadScript",
			value!({ "script": &self.script }),
		);
		session.notify(
			"script.callFunction",
			value!({
				"functionDeclaration": "function(channel){
					globalThis.beetWatches?.get(channel)?.disconnect();
					globalThis.beetWatches?.delete(channel);
				}",
				"arguments": [{ "type": "string", "value": &self.channel }],
				"target": self.page.target(Realm::Beet),
				"awaitPromise": false,
			}),
		);
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::webdriver::test_fixtures;

	#[beet_core::test]
	fn parses_a_cookie() {
		let cookie = parse_cookie(&value!({
			"name": "shared", "value": {"type": "string", "value": "xyz"},
			"domain": ".example.com", "httpOnly": true, "secure": true,
		}))
		.unwrap();
		cookie.value().xpect_eq("xyz");
		cookie.domain.xpect_eq("example.com");
		cookie.path.xpect_eq("/");
		cookie.http_only.xpect_true();
		cookie.secure.xpect_true();
		// bytes are no value a header carries
		parse_cookie(&value!({
			"name": "bin", "value": {"type": "base64", "value": "AA=="},
			"domain": "www.example.com", "path": "/",
		}))
		.xpect_none();
	}

	/// REGRESSION: a page taller than the viewport laid out narrower than a
	/// document-origin capture of it, its scrollbar taking width in one and
	/// not the other, so a full-page shot lost its right edge and an element
	/// shot clipped wherever wrapped text above it had reflowed to.
	#[beet_core::test(timeout_ms = 30_000)]
	#[ignore = "smoketest"]
	async fn captures_at_the_layout_width() {
		let page = test_fixtures::visit(&test_fixtures::page_url(
			"screenshot_overflowing",
			r#"<html><body><div style="height: 3000px">tall</div></body></html>"#,
		))
		.await;
		page.set_viewport(1280, 800).await.unwrap();
		page.evaluate("document.documentElement.clientWidth")
			.await
			.unwrap()
			.xpect_eq(value!(1280));
		let png = page
			.screenshot_with_options(&ScreenshotOptions::full_page())
			.await
			.unwrap();
		// the width, from its `IHDR` chunk
		u32::from_be_bytes(png[16..20].try_into().unwrap()).xpect_eq(1280);
		page.kill().await.unwrap();
	}

	/// A served page's `set-cookie` lands in the jar and scopes to its host,
	/// one no script may read included.
	#[cfg(feature = "server")]
	#[beet_core::test(timeout_ms = 30_000)]
	#[ignore = "smoketest"]
	async fn reads_a_served_cookie() {
		let page = PageHarness::visit(
			(),
			exchange_ext::handler(|_| {
				Response::ok_body("<h1>cookie</h1>", MediaType::Html)
					.with_header(
						"set-cookie",
						"beet_session=abc; Path=/; HttpOnly",
					)
			}),
			"/",
		)
		.await
		.unwrap();
		let host = Url::parse(page.url()).unwrap().host().unwrap().to_string();
		let cookies = page.cookies().await.unwrap().for_host(&host);
		cookies.get("beet_session").unwrap().value().xpect_eq("abc");
		cookies.get("beet_session").unwrap().http_only.xpect_true();
		page.kill().await.unwrap();
	}
}
