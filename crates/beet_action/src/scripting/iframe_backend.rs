//! The wasm fallback in a browser: a worker inside one sandboxed iframe per
//! evaluation, the realm [`ScriptSandbox`] describes.
//!
//! Compiled when the `quickjs` feature is off and the host is a [`Browser`]. Its
//! reason to exist is binary size: an embedded engine costs a few hundred KB
//! that a minimal browser build would rather not carry.
//!
//! ## Isolation
//!
//! A script runs in the worker and nowhere else. It holds no cookie, storage or
//! document of the page, makes no request, and cannot navigate, each held by a
//! test here or beside the route serving the document. It holds the globals
//! QuickJS does and no others.
//!
//! [`ScriptLimits::timeout`] is enforced. At the deadline the page stops
//! listening and removes the frame, which ends the worker and any it made: at
//! once in Firefox and WebKitGTK, and within about two seconds in Chromium,
//! which lets a busy worker run on that long. The page stays responsive
//! meanwhile, the worker having a thread of its own, and a call the script makes
//! in that time is never served.
//!
//! ## Guarantees this backend does not provide
//!
//! Neither [`ScriptLimits::memory`] nor [`ScriptLimits::stack`] is enforced: a
//! browser offers no way to cap a worker's heap, and its stack is the engine's
//! to size. A build that needs either in a browser enables `quickjs`.
//!
//! ## The source travels as data
//!
//! The frame's document is fixed, its worker's source within it: it announces
//! itself and is handed the request over the channel a bridged run needs anyway.
//! So no fragment of a script or its input is ever embedded in markup or in
//! another script.
//!
//! ## Serving the world
//!
//! The worker posts a line, the frame relays it, and each reply travels back the
//! same way, all in post order. The page hears only messages whose
//! `event.source` is its own frame, which the browser sets and no script can
//! forge. A run stopped at its deadline has failed by then, with whatever it did
//! to the world before that left in place.
//!
//! [`Browser`]: beet_core::prelude::JsEnvironment::Browser

use crate::prelude::*;
use beet_core::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use web_sys::MessageEvent;

/// Evaluate `request` in a sandboxed worker, forwarding each console line to
/// `sink`, serving each world call through `bridge`, and returning the script's
/// completion value. The frame loads the document `sandbox` names, or the same
/// one inline.
pub(crate) async fn run_iframe<Sink>(
	request: ScriptRequest,
	sink: Sink,
	bridge: Option<&WorldBridge>,
	sandbox: Option<ScriptSandbox>,
) -> Result<Option<Value>>
where
	Sink: FnMut(ConsoleStream, &str),
{
	let document = match sandbox {
		Some(sandbox) => FrameDocument::Served(sandbox.src),
		None => {
			FrameDocument::Inline(SandboxDocument::default().inline_html()?)
		}
	};
	run_in(document, request, sink, bridge).await
}

/// What a frame loads.
enum FrameDocument {
	/// A document at this address.
	Served(SmolStr),
	/// A document's own markup.
	Inline(String),
}

impl FrameDocument {
	/// Why a frame loading this document may never have announced itself.
	fn unanswered(&self) -> BevyError {
		match self {
			Self::Served(src) => bevyhow!(
				"iframe: the script sandbox at `{src}` never started: does a \
beet router answer this page's origin, and its policy let itself be framed?"
			),
			Self::Inline(_) => bevyhow!(
				"iframe: the inline script sandbox never started, as under a page \
whose own policy forbids `eval` or inline script: a world with a `Router` frames the \
one its server answers"
			),
		}
	}
}

/// [`run_iframe`], over any document.
async fn run_in<Sink>(
	document: FrameDocument,
	request: ScriptRequest,
	mut sink: Sink,
	bridge: Option<&WorldBridge>,
) -> Result<Option<Value>>
where
	Sink: FnMut(ConsoleStream, &str),
{
	let timeout = request.limits.timeout;
	let request = request.to_line()?;
	// a frame's messages are delivered by the event loop, so none arrives before
	// this function first yields
	let frame = FrameGuard::attach(&document)?;
	let mut messages = frame.messages()?;

	let run = async {
		frame.announced(&mut messages, &document).await?;
		frame.post(&request)?;
		while let Some(event) = messages.next_event().await {
			let Some(line) = event.data().as_string() else {
				continue;
			};
			match protocol::apply_event(&line, &mut sink) {
				protocol::Received::Continue => {}
				protocol::Received::Call(call) => {
					// a call with no bridge can only be the script posting the
					// protocol itself, which there is nothing to answer.
					let Some(bridge) = bridge else { continue };
					frame.post(&bridge.serve_line(call).await?)?;
				}
				protocol::Received::Done(result) => {
					return result.map_err(|err| bevyhow!("iframe: {err}"));
				}
			}
		}
		bevybail!("iframe: frame closed without a result")
	};
	// the listener and the frame drop here, on every path, in that order: the
	// page stops hearing the run, then ends it.
	async_ext::timeout(timeout, run)
		.await
		.unwrap_or_else(|_| bevybail!("iframe: script timed out"))
}

/// Owns an attached runner frame, removing it from the document on drop, which
/// ends every worker in it.
struct FrameGuard {
	frame: web_sys::HtmlIFrameElement,
}

impl FrameGuard {
	/// Attach a hidden, opaque-origin frame loading `document`.
	fn attach(document: &FrameDocument) -> Result<Self> {
		let page = web_sys::window()
			.and_then(|window| window.document())
			.ok_or_else(|| bevyhow!("iframe: no document in this realm"))?;
		let frame = page
			.create_element("iframe")
			.map_err(|err| bevyhow!("iframe: create: {err:?}"))?
			.dyn_into::<web_sys::HtmlIFrameElement>()
			.map_err(|_| {
				bevyhow!("iframe: created element is not an iframe")
			})?;
		frame
			.set_attribute("sandbox", ScriptSandbox::SANDBOX)
			.map_err(|err| bevyhow!("iframe: sandbox: {err:?}"))?;
		frame
			.set_attribute("style", "display:none")
			.map_err(|err| bevyhow!("iframe: style: {err:?}"))?;
		match document {
			FrameDocument::Served(src) => frame.set_src(src),
			FrameDocument::Inline(html) => frame.set_srcdoc(html),
		}
		// beside the body, whose children are the world's: a repaint of them
		// removes whatever else it finds there, and the run with it
		page.document_element()
			.ok_or_else(|| bevyhow!("iframe: document has no root"))?
			.append_child(&frame)
			.map_err(|err| bevyhow!("iframe: attach: {err:?}"))?;
		Self { frame }.xok()
	}

	/// The frame's own window, readable across the opaque origin, unlike the
	/// frame's document.
	fn window(&self) -> Result<web_sys::Window> {
		self.frame
			.content_window()
			.ok_or_else(|| bevyhow!("iframe: frame has no window"))
	}

	/// Every message this frame posts to the page, and no other's: the sending
	/// window *is* the credential.
	fn messages(&self) -> Result<HtmlEventListener<MessageEvent>> {
		let window = web_sys::window()
			.ok_or_else(|| bevyhow!("iframe: no window in this realm"))?;
		let frame: JsValue = self.window()?.into();
		HtmlEventListener::queue()
			.listen_filtered("message", window, move |event: &MessageEvent| {
				event
					.source()
					.is_some_and(|source| frame == JsValue::from(source))
			})
			.xok()
	}

	/// Wait for the frame's [`ScriptSandbox::READY`], failing once `document` has
	/// loaded without it.
	async fn announced(
		&self,
		messages: &mut HtmlEventListener<MessageEvent>,
		document: &FrameDocument,
	) -> Result {
		let mut loaded = HtmlEventListener::<web_sys::Event>::new_with_target(
			"load",
			self.frame.clone(),
		);
		let ready = core::pin::pin!(async {
			while let Some(event) = messages.next_event().await {
				if event.data() == ScriptSandbox::READY {
					return;
				}
			}
		});
		let silent = core::pin::pin!(async {
			loaded.next_event().await;
			time_ext::sleep(ScriptSandbox::GRACE).await;
		});
		match async_ext::select(ready, silent).await {
			Either::Left(_) => Ok(()),
			Either::Right(_) => Err(document.unanswered()),
		}
	}

	/// Post one line into the frame.
	fn post(&self, line: &str) -> Result<()> {
		self.window()?
			.post_message(&line.into(), "*")
			.map_err(|err| bevyhow!("iframe: post: {err:?}"))
	}
}

impl Drop for FrameGuard {
	fn drop(&mut self) { self.frame.remove(); }
}

/// Browser-only, so these need a real DOM: `#[beet_core::test(browser)]`
/// skips them everywhere except a browser-hosted suite (the deno wasm runner
/// has no `document`).
///
/// Run by `just test-core-browser`, in the build of this crate with no `quickjs`.
#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::scripting::test_ext::*;
	use beet_core::prelude::*;

	#[beet_core::test(browser)]
	async fn transforms_its_input() {
		run_script::<i64, i64>("input + 1", 41)
			.await
			.unwrap()
			.xpect_eq(42);
	}

	/// A page repainted while a script runs takes nothing of the run with it.
	#[beet_core::test(browser)]
	async fn a_run_outlives_a_repaint_of_the_page() {
		let run = core::pin::pin!(run_script::<i64, i64>("input + 1", 41));
		// what a painter does with an element of the body it never painted
		let repaints = core::pin::pin!(async {
			loop {
				while let Some(stray) =
					document_ext::body().query_selector("iframe").unwrap()
				{
					stray.remove();
				}
				time_ext::sleep_millis(1).await;
			}
		});
		match async_ext::select(run, repaints).await {
			Either::Left((answer, _)) => answer.unwrap().xpect_eq(42),
			Either::Right(_) => unreachable!("a page is repainted for ever"),
		};
	}

	#[beet_core::test(browser)]
	async fn splits_the_console_streams() {
		let script = Script::<(), ()>::new(
			r#"{ console.log("out"); console.error("err") }"#,
		);
		AsyncPlugin::world()
			.run_async_local_then(move |world| async move {
				script
					.run_captured((), world, &ScriptConfig::default())
					.await
			})
			.await
			.unwrap()
			.xpect_eq("out\n".to_string());
	}

	/// The source reaches the frame as data over the message channel, so markup
	/// inside a script is never markup to the document that runs it.
	#[beet_core::test(browser)]
	async fn markup_in_a_script_survives_the_crossing() {
		run_script::<(), String>(r#""a </script> b <!-- c " + (1 < 2)"#, ())
			.await
			.unwrap()
			.xpect_eq("a </script> b <!-- c true".to_string());
	}

	/// The headline capability, over the frame's message channel: a read after a
	/// write sees the write, because each call is served against the live world
	/// before the next one is made.
	#[beet_core::test(browser)]
	async fn a_script_reads_its_own_write() {
		let mut world = test_world();
		run_leaf(
			&mut world,
			r#"{
			const entry = await world.spawn({ "Name": "ada" });
			const name = await world.get(entry, "Name");
			await world.insert(entry, "Name", name + " lovelace");
			}"#,
		)
		.await
		.unwrap();
		world
			.query::<&Name>()
			.iter(&world)
			.next()
			.unwrap()
			.as_str()
			.xpect_eq("ada lovelace");
	}

	/// A refused write rejects the promise at the call site rather than failing
	/// the run, so the script can catch it.
	#[beet_core::test(browser)]
	async fn a_refused_write_is_catchable_in_the_script() {
		let mut world = test_world();
		DynamicComponents::register(
			&mut world,
			"com.example.game#refused",
			ValueSchema::Any,
		)
		.unwrap();
		let entity = world.spawn(Name::new("ada")).id();
		run_leaf_with(
			&mut world,
			r#"{
			const [entry] = await world.entities("Name");
			try {
				await world.insert(entry, "Name", "bob");
			} catch (err) {
				await world.insert(entry, "com.example.game#refused", err.message);
			}
			}"#,
			// everything but the name, so the catch block can still record what
			// it was refused
			ScriptConfig {
				write: GlobFilter::default().with_exclude("*Name"),
				..default()
			},
		)
		.await
		.unwrap();
		world
			.entity(entity)
			.get::<Name>()
			.unwrap()
			.as_str()
			.xpect_eq("ada");
		read_value(&mut world, entity, "com.example.game#refused")
			.to_string()
			.xpect_contains("may not write");
	}

	/// A withheld world is absent, not inert: `world: false` leaves the script
	/// no `world` to reach for, on this backend as on every other.
	#[beet_core::test(browser)]
	async fn a_worldless_script_has_no_world_global() {
		run_script_with::<(), String>(
			"typeof world",
			(),
			ScriptConfig::default().without_world(),
		)
		.await
		.unwrap()
		.xpect_eq("undefined".to_string());
	}

	/// A script holds no name for the page it runs in, nor for a page's storage:
	/// what stands where one is found is
	/// [`cannot_reach_the_pages_storage`].
	#[beet_core::test(browser)]
	async fn has_no_name_for_the_page() {
		for source in [
			"parent.document.title",
			"localStorage.getItem('x')",
			"document.cookie",
		] {
			run_script::<(), ()>(source, ()).await.unwrap_err();
		}
	}

	/// How long after its deadline a stopped run may take to settle.
	const SETTLE: Duration = Duration::from_millis(500);

	/// A config bounding a script to `millis`.
	fn within(millis: u64) -> ScriptConfig {
		ScriptConfig::default().with_limits(ScriptLimits {
			timeout: Duration::from_millis(millis),
			..default()
		})
	}

	/// The script's answer in a worker with every host global left in place, what
	/// the walls hold back from a script that found a way to any of them: `walled`
	/// by the policy or in the same frame with none.
	async fn run_open(walled: bool, source: &str) -> Value {
		let document = SandboxDocument::new(&open_worker());
		let document = match walled {
			true => document.inline_html().unwrap(),
			false => document.html(),
		};
		let origin = web_sys::window().unwrap().origin();
		super::run_in(
			super::FrameDocument::Inline(document),
			ScriptRequest {
				source: ScriptBody::wrap(source),
				input: Value::Str(origin.into()),
				limits: within(5_000).limits,
				world: false,
				console: true,
			},
			|_, _| {},
			None,
		)
		.await
		.unwrap()
		.unwrap()
	}

	/// A runaway script fails at its deadline with the page live throughout, and
	/// the next script runs.
	#[beet_core::test(browser)]
	async fn a_runaway_script_is_stopped_at_its_deadline() {
		// ticks beside the script, on the page's own thread
		let ticks = Store::<u32>::default();
		let stopped = Store::<bool>::default();
		let ticking = async {
			while !stopped.get() {
				time_ext::sleep_millis(20).await;
				ticks.set(ticks.get() + 1);
			}
		};
		let started = Instant::now();
		let running = async {
			let result = run_script_with::<(), ()>(
				"{ while (true) {} }",
				(),
				within(500),
			)
			.await;
			stopped.set(true);
			result
		};
		let (result, _) = futures_lite::future::zip(running, ticking).await;
		result.unwrap_err().to_string().xpect_contains("timed out");
		started
			.elapsed()
			.xpect_greater_than(Duration::from_millis(490))
			.xpect_less_than(Duration::from_millis(500) + SETTLE);
		// 25 at most, and none at all where the script held the page's thread
		ticks.get().xpect_greater_than(5);
		run_script::<i64, i64>("input + 1", 41)
			.await
			.unwrap()
			.xpect_eq(42);
	}

	/// A run stopped at its deadline is never served again, though its worker may
	/// yet be calling.
	#[beet_core::test(browser)]
	async fn a_stopped_run_is_not_served() {
		let mut world = test_world();
		run_leaf_with(
			&mut world,
			r#"{ while (true) await world.spawn({ "Name": "ada" }); }"#,
			within(500),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("timed out");
		let mut names = world.query::<&Name>();
		let served = names.iter(&world).count();
		served.xpect_greater_than(0);
		time_ext::sleep(SETTLE).await;
		world.update_local();
		names.iter(&world).count().xpect_eq(served);
	}

	/// A request leaves the frame where the policy is down and none does where it
	/// is up. Only `fetch` tells a script which happened, so every other path is
	/// counted by a server, beside the route serving the document in
	/// `beet_router`.
	#[beet_core::test(browser)]
	async fn cannot_reach_the_network() {
		for keepalive in [false, true] {
			let source = format!(
				"fetch(input, {{ mode: 'no-cors', keepalive: {keepalive} }})\
				 .then(() => true, () => false)"
			);
			run_open(false, &source).await.xpect_eq(value!(true));
			run_open(true, &source).await.xpect_eq(value!(false));
		}
	}

	/// The frame's opaque origin alone, its policy down and every global left in
	/// place, keeps the page's storage from a script: what opens for the page is
	/// refused to it, and what it says on a channel of the origin's is not heard.
	#[beet_core::test(browser)]
	async fn cannot_reach_the_pages_storage() {
		const REACH: &str = r#"(async () => {
			const name = "beet-sandbox-canary";
			const tried = async (func) => {
				try { await func(); return "reached"; } catch { return "refused"; }
			};
			const reached = [
				await tried(() => new Promise((resolve, reject) => {
					const open = indexedDB.open(name);
					open.onsuccess = () => resolve(open.result.close());
					open.onerror = reject;
				})),
				await tried(() => caches.open(name)),
			];
			const channel = new BroadcastChannel(name);
			channel.postMessage(reached.join());
			// what was said is sent by the time this answers
			await new Promise((done) => setTimeout(done, 200));
			channel.close();
			return reached;
		})()"#;
		let mut heard =
			WebChannel::listen("beet-sandbox-canary").unwrap().unwrap();
		let mut said = async || {
			async_ext::select(
				core::pin::pin!(heard.next_event()),
				core::pin::pin!(time_ext::sleep(SETTLE)),
			)
			.await
			.xmap(|either| match either {
				Either::Left((message, _)) => message?.data().as_string(),
				Either::Right(_) => None,
			})
		};
		run_open(false, REACH)
			.await
			.xpect_eq(value!(["refused", "refused"]));
		said().await.xpect_none();
		// the page itself reaches each, so the frame is what refused
		js_sys::eval(REACH).unwrap();
		said().await.unwrap().xpect_eq("reached,reached");
	}

	/// A script has no address to leave by: assigning one does nothing, and the
	/// script goes on to answer.
	#[beet_core::test(browser)]
	async fn cannot_navigate() {
		run_open(
			true,
			"{ try { location.href = input } catch {} \
			 try { location = input } catch {} \
			 await new Promise((done) => setTimeout(done, 200)); \
			 return location.protocol }",
		)
		.await
		.xpect_eq(value!("blob:"));
		run_script::<(), String>("typeof location", ())
			.await
			.unwrap()
			.xpect_eq("undefined".to_string());
	}

	/// A nested worker's globals are whole again, so the policy holds there too,
	/// and a script has no `Worker` to make one with.
	#[beet_core::test(browser)]
	async fn cannot_mint_a_realm() {
		let nested = r#"new Promise((done) => {
			const body = "fetch('" + input + "', { mode: 'no-cors' })" +
				".then(() => postMessage(true), () => postMessage(false))";
			new Worker(URL.createObjectURL(new Blob([body]))).onmessage =
				({ data }) => done(data);
		})"#;
		run_open(false, nested).await.xpect_eq(value!(true));
		run_open(true, nested).await.xpect_eq(value!(false));
		run_script::<(), Vec<String>>(
			"[typeof Worker, typeof SharedWorker, typeof Blob]",
			(),
		)
		.await
		.unwrap()
		.xpect_eq(vec!["undefined".to_string(); 3]);
	}

	/// Its failure is the one the embedded engine gives.
	#[beet_core::test(browser)]
	async fn a_host_global_is_a_reference_error() {
		host_globals_are_reference_errors().await;
	}

	/// A script holds no global QuickJS lacks, but the two constants Chromium
	/// will not delete.
	#[beet_core::test(browser)]
	async fn holds_no_global_quickjs_lacks() {
		let kept = kept_globals();
		run_script_with::<(), Vec<String>>(
			SCRIPT_GLOBALS,
			(),
			ScriptConfig::default().without_world(),
		)
		.await
		.unwrap()
		.into_iter()
		.filter(|name| !kept.contains(name))
		.collect::<Vec<_>>()
		.xpect_eq(vec!["PERSISTENT".to_string(), "TEMPORARY".into()]);
	}

	/// A world naming a sandbox document runs its scripts in that one, and a
	/// document that never announces itself fails the run at once, saying so.
	#[beet_core::test(browser)]
	async fn runs_in_the_document_the_world_names() {
		let run = async |html: &str| {
			let mut world = test_world();
			let encoded = js_sys::encode_uri_component(html);
			world
				.spawn(ScriptSandbox::new(format!("data:text/html,{encoded}")));
			run_leaf(&mut world, r#"await world.spawn({ "Name": "ada" })"#)
				.await
				.map(|_| world.query::<&Name>().iter(&world).count())
		};
		run(&SandboxDocument::default().inline_html().unwrap())
			.await
			.unwrap()
			.xpect_eq(1);
		run("<p>not found")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("never started");
	}
}
