//! The embedded QuickJS engine, the primary [`Script`] backend on every target.
//!
//! One body of engine code serves native and wasm, `rquickjs` building its C
//! engine for `wasm32-unknown-unknown` as well as native.
//!
//! The wasm engine has zero ambient authority by construction: it is the C
//! engine compiled to wasm inside beet's own module, with no host bindings at
//! all. Its one import is a clock, which beet satisfies in-module (see
//! [`__rquickjs_host_now_us`]), so the final artifact imports nothing custom.

use super::quickjs_engine::Pumped;
use super::quickjs_engine::ScriptEngine;
use crate::prelude::ConsoleStream;
use crate::prelude::ScriptConfig;
use crate::prelude::WorldBridge;
use beet_core::prelude::*;
use rquickjs::CatchResultExt;
use rquickjs::Function;
use rquickjs::Value as JsValue;

/// Where a script's `console` writes.
pub(super) type ConsoleSink = Box<dyn FnMut(ConsoleStream, &str)>;

/// The engine's single host import on wasm: microseconds since the unix epoch.
///
/// The wasm build of quickjs has no OS beneath it, so its `Date` implementation
/// reaches out through this one extern, which rquickjs's wasm shim declares and beet
/// defines here. Defining it *in-module* is what leaves the final artifact with
/// no imports of its own to satisfy.
///
/// The engine's timezone is fixed at UTC (there is no tz database to consult),
/// so this is a wall clock and nothing more.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn __rquickjs_host_now_us() -> f64 {
	js_sys::Date::now() * 1000.0
}

/// How the script's own promise settled, as [`world_pump`] recorded it.
#[derive(serde::Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Completion {
	/// It resolved, with the value the script produced (absent when it produced
	/// none).
	Ok {
		#[serde(default)]
		value: Option<Value>,
	},
	/// It rejected, with the flattened failure.
	Err { message: String },
}

/// The one embedded evaluation path: evaluate `source` in `engine`, which it
/// consumes, under `config`, serving
/// every world call it makes through `bridge` as it makes it.
///
/// `source` is an async function body wrapped by [`ScriptBody::wrap`], so the
/// evaluation always yields a promise; `input` is bound to the `input` global,
/// and the value the script returns comes back as a [`Value`], absent when it
/// returned none. What globals it sees at all is `config`'s to say: a withheld
/// `console` or `world` is simply not installed, so reaching for it is an
/// ordinary catchable `ReferenceError`.
///
/// The engine is synchronous and its `Context` is `!Send`, so this is a local
/// future: it never holds a `Ctx` across an await. A bridged run pumps between
/// awaits — one re-entry to drain the job queue and take what the script asked
/// for, then each call served with nothing held — which is what lets an
/// operation be asynchronous, and what makes a read see the write before it.
///
/// [`ScriptBody::wrap`]: crate::prelude::ScriptBody::wrap
pub(crate) async fn run_quickjs<Sink>(
	engine: ScriptEngine,
	source: &str,
	input: &Value,
	config: &ScriptConfig,
	bridge: Option<&WorldBridge>,
	sink: Sink,
) -> Result<Option<Value>>
where
	Sink: 'static + FnMut(ConsoleStream, &str),
{
	let input = input.to_json_string();
	engine.start(&config.limits, Box::new(sink));
	let bounded = &engine.bounded;

	// one context entry evaluates. An unbridged run settles its promise here and
	// yields the value; a bridged one hands the promise to the pump and yields
	// `None`, since the pump is what records how it settled.
	let settled = bounded.with(|cx| -> Result<Option<String>> {
		// bind `input` by parsing the JSON encoding into a live value.
		cx.globals()
			.set("input", cx.json_parse(input)?)
			.map_err(|err| bevyhow!("quickjs: failed to bind input: {err}"))?;
		let output = cx
			.eval::<JsValue, _>(source)
			.catch(&cx)
			.map_err(|err| bounded.error(err))?;
		if bridge.is_some() {
			return cx
				.globals()
				.get::<_, Function>("__world_begin")
				.map_err(|err| bevyhow!("quickjs: world pump: {err}"))?
				.call::<_, ()>((output,))
				.catch(&cx)
				.map_err(|err| bounded.error(err))
				.map(|_| None);
		}
		// settle the returned promise, then drain what is left, so trailing
		// microtasks get to run.
		let output = bounded.settle(&cx, output)?;
		bounded.drain_jobs(&cx)?;
		cx.json_stringify(output)
			.catch(&cx)
			.map_err(|err| bounded.error(err))?
			.map(|output| output.to_string())
			.transpose()
			.map_err(|err| bounded.error(err))
	})?;

	match bridge {
		Some(bridge) => drive_bridge(&engine, bridge).await,
		None => settled
			.map(|output| {
				json_ext::from_str(&output).map_err(|err| {
					bevyhow!("quickjs: failed to decode output: {err}")
				})
			})
			.transpose(),
	}
}

/// Serve the script's world calls until its own promise settles, and answer
/// with the value it settled with (absent when it produced none).
///
/// A call answered here resolves a promise, which queues more work, which may
/// ask again. The engine is only entered between awaits, never across one.
async fn drive_bridge(
	engine: &ScriptEngine,
	bridge: &WorldBridge,
) -> Result<Option<Value>> {
	let bounded = &engine.bounded;
	loop {
		match bounded.pump(&engine.calls)? {
			Pumped::Done(done) => {
				return match json_ext::from_str::<Completion>(&done)
					.map_err(|err| bevyhow!("quickjs: world pump: {err}"))?
				{
					Completion::Ok { value } => value.xok(),
					Completion::Err { message } => {
						Err(bevyhow!("quickjs: {message}"))
					}
				};
			}
			Pumped::Calls(calls) => {
				for call in calls {
					// the shim is the only writer, so a line that is no JSON can
					// only be a bug in it, with no id to correlate.
					let call = Value::parse_json(&call).map_err(|err| {
						bevyhow!(
							"quickjs: malformed world call `{call}`: {err}"
						)
					})?;
					bounded.answer(&bridge.serve_value(call).await?)?;
				}
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::ScriptEngine;
	use crate::prelude::*;
	use crate::scripting::quickjs_engine::EngineGlobals;
	use crate::scripting::test_ext::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	async fn increments_a_number() {
		AsyncPlugin::world()
			.spawn((
				Value::from("input + 1"),
				ScriptAction::<i64, i64>::default(),
			))
			.call::<i64, i64>(41)
			.await
			.unwrap()
			.xpect_eq(42);
	}

	#[beet_core::test]
	async fn concatenates_strings() {
		AsyncPlugin::world()
			.spawn((
				Value::from(r#""hello " + input"#),
				ScriptAction::<String, String>::default(),
			))
			.call::<String, String>("world".to_string())
			.await
			.unwrap()
			.xpect_eq("hello world".to_string());
	}

	#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
	struct Player {
		name: String,
		score: i64,
	}

	#[beet_core::test]
	async fn mutates_a_struct_field() {
		AsyncPlugin::world()
			.spawn((
				Value::from("{ input.score += 10; return input }"),
				ScriptAction::<Player, Player>::default(),
			))
			.call::<Player, Player>(Player {
				name: "ada".to_string(),
				score: 5,
			})
			.await
			.unwrap()
			.xpect_eq(Player {
				name: "ada".to_string(),
				score: 15,
			});
	}

	/// Parity with the out-of-process backends, which run the same source through
	/// a runner that awaits a returned promise. Without this the embedded engine
	/// would JSON-stringify the `Promise` object itself, so a script that works on
	/// the dev-speed backend would fail on the primary one.
	#[beet_core::test]
	async fn awaits_an_async_script() {
		run_script::<(), i64>(
			"Promise.resolve(20).then(value => value * 2)",
			(),
		)
		.await
		.unwrap()
		.xpect_eq(40);
	}

	/// A promise that can never settle is an error, not a hang: the job queue
	/// running dry with it still pending says so outright.
	#[beet_core::test]
	async fn an_unsettleable_promise_errors() {
		run_script::<(), i64>("new Promise(() => {})", ())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("never settle");
	}

	/// An expression body answers with its own value, so a typed output that
	/// never arrives is an
	/// error naming the one way to answer, not an opaque serde type mismatch.
	#[beet_core::test]
	async fn a_valueless_script_names_the_return() {
		run_script::<(), String>(r#"console.log("noise")"#, ())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("the expression body evaluated to `undefined`");
	}

	/// The corollary: an output that accepts null tolerates the same script, so
	/// a leaf run for its effects needs no ceremony.
	#[beet_core::test]
	async fn a_valueless_script_suits_a_valueless_output() {
		run_script::<(), ()>(r#"console.log("noise")"#, ())
			.await
			.unwrap();
	}

	/// Parity again: every other backend installs a `console`, so a stray
	/// `console.log` in a pure transform must not be a `ReferenceError` here.
	#[beet_core::test]
	async fn a_pure_run_still_has_a_console() {
		run_script::<(), i64>(r#"{ console.log("noise"); return 7 }"#, ())
			.await
			.unwrap()
			.xpect_eq(7);
	}

	/// A withheld global is simply absent, so reaching for it throws the
	/// ordinary error a script can catch.
	#[beet_core::test]
	async fn a_withheld_console_is_a_reference_error() {
		run_script_with::<(), i64>(
			r#"{ try { console.log("noise"); return 1 } catch (err) { return err instanceof ReferenceError ? 2 : 3 } }"#,
			(),
			ScriptConfig::default().without_console(),
		)
		.await
		.unwrap()
		.xpect_eq(2);
	}

	#[beet_core::test]
	async fn parse_errors_propagate() {
		AsyncPlugin::world()
			.spawn((
				Value::from("this is not valid js ((("),
				ScriptAction::<i64, i64>::default(),
			))
			.call::<i64, i64>(0)
			.await
			.unwrap_err();
	}

	/// The body is an arrow function body: a block answers with `return`, and an
	/// object literal is parenthesised the way an arrow returns one. Both halves
	/// of the rule in one place, since the rule is the whole authoring contract.
	#[beet_core::test]
	async fn a_block_body_answers_with_return() {
		run_script::<i64, i64>(
			"{ const doubled = input * 2; return doubled; }",
			21,
		)
		.await
		.unwrap()
		.xpect_eq(42);
		run_script::<(), Value>(r#"({ name: "ada" })"#, ())
			.await
			.unwrap()
			.xpect_eq(value!({ "name": "ada" }));
	}

	/// The rule is strict about the leading brace, so the two ways to get it
	/// wrong earn a hint rather than a bare `SyntaxError`: statements without a
	/// block, and a `return` an expression body has no room for.
	#[beet_core::test]
	async fn a_misshapen_body_is_hinted() {
		run_script::<(), i64>("return 7", ())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("drop the `return`");
		run_script::<(), i64>("const seven = 7; seven", ())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("wrap it in `{ }`");
	}

	/// A script has no ambient authority: the host's own globals are simply not
	/// there to reach for.
	#[beet_core::test]
	async fn has_no_host_globals() {
		run_script::<(), Vec<String>>(
			"[typeof fetch, typeof Deno, typeof process, typeof require]",
			(),
		)
		.await
		.unwrap()
		.xpect_eq(vec!["undefined".to_string(); 4]);
	}

	/// Its failure is the one a browser's sandbox gives.
	#[beet_core::test]
	async fn a_host_global_is_a_reference_error() {
		crate::scripting::test_ext::host_globals_are_reference_errors().await;
	}

	/// A runaway loop is cut off at the wall-clock deadline by the interrupt
	/// handler, and the host is unharmed: the next script runs normally.
	#[beet_core::test]
	async fn infinite_loop_stops_at_the_deadline() {
		run_script_with::<(), ()>(
			"{ while (true) {} }",
			(),
			ScriptConfig::default().with_limits(ScriptLimits {
				timeout: Duration::from_millis(200),
				..default()
			}),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("timed out");
		// the host survived the containment
		run_script::<i64, i64>("input + 1", 1)
			.await
			.unwrap()
			.xpect_eq(2);
	}

	/// An endlessly re-queueing microtask chain is bounded too: each individual
	/// job returns, so only the drain loop's own deadline check stops it.
	#[beet_core::test]
	async fn runaway_microtasks_stop_at_the_deadline() {
		run_script_with::<(), ()>(
			"{ const loop = () => Promise.resolve().then(loop); loop() }",
			(),
			ScriptConfig::default().with_limits(ScriptLimits {
				timeout: Duration::from_millis(200),
				..default()
			}),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("timed out");
	}

	/// An allocation bomb is contained by the memory cap, not the clock.
	#[beet_core::test]
	async fn allocation_bomb_hits_the_memory_cap() {
		run_script_with::<(), ()>(
			"{ const held = []; while (true) held.push(new Array(100000).fill(0)) }",
			(),
			ScriptConfig::default().with_limits(ScriptLimits {
				memory: 8 * 1024 * 1024,
				..default()
			}),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("out of memory");
	}

	/// Recurses without end under the default [`ScriptLimits::stack`], by a plain
	/// call and by a callback a level of a tree. Each must go deep enough for an
	/// ordinary script, then raise a `RangeError` the script itself can catch,
	/// rather than overflowing the host stack.
	async fn assert_recursion_is_deep_then_raises() {
		run_script::<(), u32>(
			"{ let count = 0; const recurse = () => { count++; recurse() }; \
			 try { recurse() } catch (err) { \
			 if (!(err instanceof RangeError)) throw err } return count }",
			(),
		)
		.await
		.unwrap()
		.xpect_greater_or_equal_to(100);
		run_script::<(), u32>(
			"{ let tree = { children: [] }; \
			 for (let i = 0; i < 5000; i++) tree = { children: [tree] }; \
			 let deepest = 0; const walk = (node, depth) => { \
			 deepest = Math.max(deepest, depth); \
			 node.children.forEach(child => walk(child, depth + 1)) }; \
			 try { walk(tree, 1) } catch (err) { \
			 if (!(err instanceof RangeError)) throw err } return deepest }",
			(),
		)
		.await
		.unwrap()
		.xpect_greater_or_equal_to(30);
	}

	/// On a thread of 1MB, the smallest a desktop gives.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	fn recursion_is_deep_then_raises() {
		std::thread::Builder::new()
			.stack_size(1024 * 1024)
			.spawn(|| {
				async_ext::block_on(assert_recursion_is_deep_then_raises())
			})
			.unwrap()
			.join()
			.unwrap();
	}

	#[cfg(target_arch = "wasm32")]
	#[beet_core::test]
	async fn recursion_is_deep_then_raises() {
		assert_recursion_is_deep_then_raises().await;
	}

	#[cfg(target_arch = "wasm32")]
	#[beet_core::test(browser)]
	async fn recursion_is_deep_then_raises_in_a_page() {
		assert_recursion_is_deep_then_raises().await;
	}

	/// Collects the streamed console output into buffers for assertions.
	#[derive(Debug, Default)]
	struct ConsoleOutput {
		stdout: Vec<String>,
		stderr: Vec<String>,
	}

	/// Run a script with a capturing sink, collecting its streamed output. The sink
	/// must be `'static`, so it shares the buffer through an `Rc` rather than
	/// borrowing the local.
	///
	/// Straight to the backend, since the point is the split the host-facing
	/// [`Script::run_captured`] flattens into one body.
	async fn capture(script: &str, input: Value) -> ConsoleOutput {
		use std::cell::RefCell;
		use std::rc::Rc;
		let output = Rc::new(RefCell::new(ConsoleOutput::default()));
		let sink = output.clone();
		let config = ScriptConfig::default();
		super::run_quickjs(
			ScriptEngine::new(EngineGlobals::new(&config)).unwrap(),
			&ScriptBody::wrap(script),
			&input,
			&ScriptConfig::default(),
			None,
			move |stream, msg| {
				let mut out = sink.borrow_mut();
				match stream {
					ConsoleStream::Stdout => out.stdout.push(msg.to_string()),
					ConsoleStream::Stderr => out.stderr.push(msg.to_string()),
				}
			},
		)
		.await
		.unwrap();
		// the sink (and its `Rc` clone) is dropped with the context inside
		// `run_quickjs`, leaving `output` the sole owner.
		Rc::try_unwrap(output).unwrap().into_inner()
	}

	/// Values `JSON.stringify` cannot render (undefined, BigInt) still print as
	/// something, rather than as an empty string or a thrown `TypeError`.
	#[beet_core::test]
	async fn console_formats_unstringifiable_values() {
		capture(r#"console.log(undefined, 1n, "x")"#, Value::Null)
			.await
			.stdout
			.xpect_eq(vec!["undefined 1 x".to_string()]);
	}

	#[beet_core::test]
	async fn console_log_streams_stdout() {
		let output =
			capture(r#"console.log("hello world")"#, Value::Null).await;
		output.stdout.xpect_eq(vec!["hello world".to_string()]);
		output.stderr.xpect_empty();
	}

	#[beet_core::test]
	async fn console_reads_input_and_splits_streams() {
		let output = capture(
			r#"{ console.log(input.name); console.error("oops") }"#,
			value!({ "name": "ada" }),
		)
		.await;
		output.stdout.xpect_eq(vec!["ada".to_string()]);
		output.stderr.xpect_eq(vec!["oops".to_string()]);
	}

	/// The job queue drains after the top-level eval, so a microtask scheduled by a
	/// resolved promise still runs and its output streams. The old
	/// buffer-after-eval shim missed it.
	#[beet_core::test]
	async fn drains_async_microtasks() {
		capture(
			r#"Promise.resolve().then(() => console.log("later"))"#,
			Value::Null,
		)
		.await
		.stdout
		.xpect_eq(vec!["later".to_string()]);
	}
}
