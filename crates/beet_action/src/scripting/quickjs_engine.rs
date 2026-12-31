//! An engine a script is run in: built whole before the script is known, so one
//! may be made ready ahead ([`SpareEngine`]), and run once.
use super::quickjs_backend::ConsoleSink;
use crate::prelude::ConsoleStream;
use crate::prelude::ScriptConfig;
use crate::prelude::ScriptLimits;
use crate::prelude::ScriptSandbox;
use crate::prelude::WorldReply;
use crate::scripting::dynamic::WORLD_SHIM;
use alloc::rc::Rc;
use beet_core::prelude::*;
use core::cell::Cell;
use core::cell::RefCell;
use rquickjs::CatchResultExt;
use rquickjs::Context;
use rquickjs::Ctx;
use rquickjs::Function;
use rquickjs::Runtime;
use rquickjs::Value as JsValue;
use rquickjs::function::MutFn;
use rquickjs::qjs;

/// The globals an engine is built with, what a [`ScriptConfig`] grants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EngineGlobals {
	/// Whether it has a `console`.
	pub console: bool,
	/// Whether it has a `world`.
	pub world: bool,
}

impl EngineGlobals {
	/// The globals `config` grants.
	pub fn new(config: &ScriptConfig) -> Self {
		Self {
			console: config.console,
			world: config.world,
		}
	}
}

/// An engine holding its globals and nothing of any script. Running one
/// consumes it, so nothing a script leaves behind reaches the next.
pub(crate) struct ScriptEngine {
	pub(super) bounded: BoundedRuntime,
	globals: EngineGlobals,
	/// The calls a script made of its `world`: the engine runs on this thread,
	/// so `__world_send_json` is a host function that hands one over and
	/// returns, leaving the promise it minted pending until it is answered.
	pub(super) calls: Rc<RefCell<Vec<String>>>,
	/// Where its `console` writes, set as a script starts.
	sink: Rc<RefCell<Option<ConsoleSink>>>,
}

impl ScriptEngine {
	/// Builds an engine with `globals`, evaluating the prelude of each.
	///
	/// The engine has no ambient `console` or `world` of its own, so
	/// withholding one is simply not installing it: the script reaches for a
	/// global that is not there.
	pub fn new(globals: EngineGlobals) -> Result<Self> {
		let engine = Self {
			bounded: BoundedRuntime::new()?,
			globals,
			calls: default(),
			sink: default(),
		};
		engine.bounded.with(|cx| -> Result {
			if globals.console {
				install_console(&cx, &engine.sink)?;
			}
			if globals.world {
				install_bridge(&cx, &engine.calls)?;
			}
			OK
		})?;
		engine.xok()
	}

	/// Starts the one script this engine runs: its console, limits and clock.
	pub(super) fn start(&self, limits: &ScriptLimits, sink: ConsoleSink) {
		*self.sink.borrow_mut() = Some(sink);
		self.bounded.start(limits);
	}
}

/// An engine made ready for the next script, so a script asked for by a press
/// does not wait for one: [`Self::make_ready`] builds the next at the end of the
/// frame that took the last. Each is run once, as any other.
///
/// It holds an engine's memory for as long as it waits, so a runtime opts in by
/// [`SpareEnginePlugin`].
pub struct SpareEngine {
	/// The globals of the last script run, which the next is taken to want,
	/// and those a script is granted by default until then.
	globals: EngineGlobals,
	engine: Option<ScriptEngine>,
}

impl Default for SpareEngine {
	fn default() -> Self {
		Self {
			globals: EngineGlobals::new(&ScriptConfig::default()),
			engine: None,
		}
	}
}

impl SpareEngine {
	/// The engine for a script granted `globals`: the spare where it has them
	/// and is held on this thread, else a new one.
	pub(crate) fn take(
		world: &mut World,
		globals: EngineGlobals,
	) -> Result<ScriptEngine> {
		Self::is_held_here(world)
			.then(|| world.get_non_send_mut::<Self>())
			.flatten()
			.and_then(|mut spare| {
				spare.globals = globals;
				spare.engine.take()
			})
			.filter(|engine| engine.globals == globals)
			.map(Ok)
			.unwrap_or_else(|| ScriptEngine::new(globals))
	}

	/// Whether this is the thread `world` holds its spare on, the only one that
	/// may touch it: a task on a worker borrows the world from there.
	fn is_held_here(world: &World) -> bool {
		cfg_if! {
			if #[cfg(feature = "std")] {
				world.get_resource::<SpareEngineThread>().is_some_and(
					|thread| thread.0 == std::thread::current().id(),
				)
			} else {
				// there is one thread, whatever the world holds
				let _ = world;
				true
			}
		}
	}

	/// Builds the spare the last script took.
	fn make_ready(mut spare: NonSendMut<Self>) -> Result {
		if spare.engine.is_none() {
			spare.engine = Some(ScriptEngine::new(spare.globals)?);
		}
		OK
	}
}

/// The thread a world's [`SpareEngine`] is held on, asked for first since bevy
/// panics where another reaches for it.
#[cfg(feature = "std")]
#[derive(Resource)]
struct SpareEngineThread(std::thread::ThreadId);

/// Keeps a [`SpareEngine`] ready, for a device where building one is a delay
/// its user sees.
#[derive(Default)]
pub struct SpareEnginePlugin;

impl Plugin for SpareEnginePlugin {
	fn build(&self, app: &mut App) {
		app.insert_non_send(SpareEngine::default())
			.add_systems(Last, SpareEngine::make_ready);
		#[cfg(feature = "std")]
		app.insert_resource(SpareEngineThread(std::thread::current().id()));
	}
}

/// A QuickJS runtime, bounded by a [`ScriptLimits`] once [started](Self::start).
///
/// Memory and stack are caps the engine enforces itself; time is a wall-clock
/// deadline the interrupt handler polls, which is the only one the engine cannot
/// express, so it is carried here to name a timeout in the error rather than
/// surfacing QuickJS's opaque "interrupted".
pub(super) struct BoundedRuntime {
	/// Holds the limits. The job queue is
	/// driven through `Ctx`, which is reentrant-safe inside `Context::with`,
	/// unlike `Runtime::execute_pending_job`.
	runtime: Runtime,
	context: Context,
	/// When the script's budget is spent, `None` until it starts.
	deadline: Rc<Cell<Option<Instant>>>,
}

impl BoundedRuntime {
	/// Builds a runtime and its context, unbounded until it [starts](Self::start).
	fn new() -> Result<Self> {
		let runtime =
			Runtime::new().map_err(|err| bevyhow!("quickjs: {err}"))?;
		// always set explicitly, never left to the engine default: see
		// `ScriptLimits::stack`.
		runtime.set_max_stack_size(ScriptLimits::default().stack as usize);
		let deadline = Rc::new(Cell::new(None::<Instant>));
		let interrupts = deadline.clone();
		runtime.set_interrupt_handler(Some(Box::new(move || {
			interrupts
				.get()
				.is_some_and(|deadline| Instant::now() >= deadline)
		})));
		let context = Context::full(&runtime)
			.map_err(|err| bevyhow!("quickjs: {err}"))?;
		// the engine's wasm build has no `Atomics`, so no backend holds one: a
		// script runs on one thread and shares no memory to use it on
		context
			.with(|cx| cx.globals().remove("Atomics"))
			.map_err(|err| bevyhow!("quickjs: {err}"))?;
		Self {
			runtime,
			context,
			deadline,
		}
		.xok()
	}

	/// Enters the engine, its stack measured from here. An engine is built at one
	/// depth of the host's stack and entered at others, and QuickJS bounds a
	/// script by how far it is from where it last measured, which the binding
	/// leaves at where it was built.
	pub(super) fn with<T>(&self, func: impl FnOnce(Ctx) -> T) -> T {
		self.context.with(|cx| {
			// SAFETY: the context and so its runtime are alive for `cx`, and
			// this only reads the stack pointer
			unsafe {
				qjs::JS_UpdateStackTop(qjs::JS_GetRuntime(
					cx.as_raw().as_ptr(),
				));
			}
			func(cx)
		})
	}

	/// Holds what runs from here on to `limits`, its time counted from now.
	fn start(&self, limits: &ScriptLimits) {
		// saturating rather than truncating: a `u64` ceiling above `usize::MAX`
		// means "no practical cap", not a wrapped-around tiny one.
		self.runtime
			.set_memory_limit(limits.memory.try_into().unwrap_or(usize::MAX));
		self.runtime.set_max_stack_size(limits.stack as usize);
		self.deadline.set(Some(Instant::now() + limits.timeout));
	}

	/// Whether the wall-clock budget is spent, ie an error from the engine is the
	/// interrupt handler firing rather than a fault in the script.
	fn expired(&self) -> bool {
		self.deadline
			.get()
			.is_some_and(|deadline| Instant::now() >= deadline)
	}

	/// Flatten an engine error into a message, naming a spent deadline as the
	/// timeout it is.
	pub(super) fn error(&self, err: impl core::fmt::Display) -> BevyError {
		if self.expired() {
			bevyhow!("quickjs: script timed out")
		} else {
			bevyhow!("quickjs: {err}")
		}
	}

	/// Drive the job queue until `value` settles, if it is a promise at all.
	///
	/// The embedded counterpart of the runner's `await`: a script whose last
	/// expression is a promise yields the value it resolves to, not the promise
	/// object, which is what the deno backends do and what a script author
	/// expects.
	pub(super) fn settle<'js>(
		&self,
		cx: &Ctx<'js>,
		value: JsValue<'js>,
	) -> Result<JsValue<'js>> {
		let Some(promise) = value.as_promise() else {
			return Ok(value);
		};
		loop {
			if let Some(result) = promise.result::<JsValue>() {
				return result.catch(cx).map_err(|err| self.error(err));
			}
			if self.expired() {
				return Err(self.error("awaiting the returned promise"));
			}
			if !cx.execute_pending_job() {
				return Err(bevyhow!(
					"quickjs: the returned promise can never settle: the job queue \
ran dry while it was still pending"
				));
			}
		}
	}

	/// One pump step: drain the job queue, then take whatever the script asked
	/// for while it drained, or the completion it recorded instead.
	///
	/// One re-entry into the context and no more, so nothing engine-shaped
	/// survives the return and the caller is free to await.
	///
	/// # Errors
	/// Errors when the deadline passes, or when the script is waiting on a
	/// promise nothing will ever settle.
	pub(super) fn pump(
		&self,
		queue: &Rc<RefCell<Vec<String>>>,
	) -> Result<Pumped> {
		self.with(|cx| {
			self.drain_jobs(&cx)?;
			if self.expired() {
				return Err(self.error("serving the world bridge"));
			}
			let calls = core::mem::take(&mut *queue.borrow_mut());
			if !calls.is_empty() {
				return Pumped::Calls(calls).xok();
			}
			cx.globals()
				.get::<_, Option<String>>("__world_done")
				.map_err(|err| bevyhow!("quickjs: world pump: {err}"))?
				.map(Pumped::Done)
				// nothing pending and nothing asked for: the script is waiting
				// on a promise nothing will ever settle.
				.ok_or_else(|| {
					bevyhow!(
						"quickjs: the returned promise can never settle: the job \
queue ran dry while it was still pending"
					)
				})
		})
	}

	/// Hand one reply to the shim, settling the promise its id names.
	pub(super) fn answer(&self, reply: &WorldReply) -> Result<()> {
		let reply = json_ext::to_string(reply).map_err(|err| {
			bevyhow!("quickjs: failed to encode world reply: {err}")
		})?;
		self.with(|cx| {
			cx.globals()
				.get::<_, Function>("__world_reply")
				.map_err(|err| bevyhow!("quickjs: world shim: {err}"))?
				.call::<_, ()>((cx.json_parse(reply)?,))
				.catch(&cx)
				.map_err(|err| self.error(err))
		})
	}

	/// Drain the scheduled microtask queue so a promise-based script runs to
	/// completion, stopping if the deadline passes (a script that endlessly
	/// re-queues would otherwise spin here forever, each individual job finishing
	/// too quickly for the interrupt handler to see).
	pub(super) fn drain_jobs(&self, cx: &Ctx) -> Result<()> {
		while cx.execute_pending_job() {
			if self.expired() {
				return Err(self.error("job queue"));
			}
		}
		Ok(())
	}
}

/// What one pump step found: either the script is still asking for things, or
/// it has settled.
pub(super) enum Pumped {
	/// Calls the script made while the job queue drained, in the order it made
	/// them.
	Calls(Vec<String>),
	/// The script's own promise settled, as [`world_pump`] recorded it.
	Done(String),
}

/// The `console` shim installed before every embedded eval: each call formats its
/// args and forwards them straight to the `__console_write` FFI sink, so output
/// reaches the host the moment the call runs (not buffered until `eval` returns).
/// The IIFE returns `undefined`, leaving no stray value.
///
/// Each argument reads as it does in the sandbox's worker
/// ([`ScriptSandbox::SHOW`]).
fn console_prelude() -> String {
	format!(
		r#"
(() => {{
	{}
	const write = (stream) => (...args) =>
		globalThis.__console_write(stream, args.map(show).join(' '));
	globalThis.console = {{
		log: write(0), info: write(0), debug: write(0),
		warn: write(1), error: write(1),
	}};
}})();
"#,
		ScriptSandbox::SHOW
	)
}

/// The rust half of the bridge the embedded engine cannot get from a host
/// realm: the `__world_send` encoder and the `__world_begin` completion
/// recorder the pump loop reads.
fn world_pump() -> String {
	include_str!("quickjs_pump.js")
		.replace("__DESCRIBE__", ScriptSandbox::DESCRIBE)
}

/// Installs the streaming `console`, writing to whatever `sink` holds.
fn install_console(
	cx: &Ctx<'_>,
	sink: &Rc<RefCell<Option<ConsoleSink>>>,
) -> Result<()> {
	// the single FFI sink the `console` prelude forwards every call to. `MutFn`
	// wraps the `FnMut` for QuickJS's reentrant calls; the closure writes through
	// immediately, so output streams as the script runs.
	let sink = sink.clone();
	let write = Function::new(
		cx.clone(),
		MutFn::new(move |stream: i32, msg: String| {
			let stream = match stream {
				1 => ConsoleStream::Stderr,
				_ => ConsoleStream::Stdout,
			};
			if let Some(sink) = sink.borrow_mut().as_mut() {
				sink(stream, &msg);
			}
		}),
	)
	.map_err(|err| bevyhow!("quickjs: bind console sink: {err}"))?;
	cx.globals()
		.set("__console_write", write)
		.map_err(|err| bevyhow!("quickjs: bind console: {err}"))?;

	// it evals to a discarded `Value`, so a no-value statement never errors.
	cx.eval::<JsValue, _>(console_prelude())
		.catch(cx)
		.map_err(|err| bevyhow!("quickjs: console prelude: {err}"))
		.map(|_| ())
}

/// Bind the host half of the world bridge: the sink the shim sends calls
/// through, then the pump and the shim that use it.
fn install_bridge(
	cx: &Ctx<'_>,
	queue: &Rc<RefCell<Vec<String>>>,
) -> Result<()> {
	let sender = queue.clone();
	let send = Function::new(
		cx.clone(),
		MutFn::new(move |json: String| sender.borrow_mut().push(json)),
	)
	.map_err(|err| bevyhow!("quickjs: bind world sink: {err}"))?;
	cx.globals()
		.set("__world_send_json", send)
		.map_err(|err| bevyhow!("quickjs: bind world send: {err}"))?;
	cx.eval::<JsValue, _>(world_pump())
		.catch(cx)
		.map_err(|err| bevyhow!("quickjs: world pump: {err}"))?;
	cx.eval::<JsValue, _>(WORLD_SHIM)
		.catch(cx)
		.map_err(|err| bevyhow!("quickjs: world shim: {err}"))
		.map(|_| ())
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::*;

	/// Runs `script` in `world`, on the thread holding it.
	async fn run(world: &mut World, script: &'static str) -> Result<Value> {
		world
			.run_async_local_then(move |world| async move {
				Script::<(), Value>::new(script)
					.run((), world, &ScriptConfig::default())
					.await
			})
			.await
	}

	/// Whether an engine is waiting.
	fn is_ready(app: &App) -> bool {
		app.world().non_send::<SpareEngine>().engine.is_some()
	}

	/// Marks the engine waiting, for the script that takes it to find.
	fn mark(app: &mut App) {
		app.world_mut()
			.non_send_mut::<SpareEngine>()
			.engine
			.as_ref()
			.unwrap()
			.bounded
			.with(|cx| cx.globals().set("mark", 1))
			.unwrap();
	}

	/// A script takes the engine that waits, and the next finds nothing left in
	/// its own, neither the mark nor what the script before it did.
	#[beet_core::test]
	async fn a_spare_is_run_once() {
		const SCRIPT: &str = "{ const had = [typeof mark, typeof left, \
			typeof world.left, typeof [].left].join(); globalThis.left = 1; \
			world.left = 1; Array.prototype.left = 1; return had }";
		let mut app = App::new();
		app.add_plugins((AsyncPlugin, SpareEnginePlugin));
		app.update();
		mark(&mut app);
		run(app.world_mut(), SCRIPT)
			.await
			.unwrap()
			.xpect_eq(Value::from("number,undefined,undefined,undefined"));
		for _ in 0..2 {
			app.update();
			is_ready(&app).xpect_true();
			run(app.world_mut(), SCRIPT)
				.await
				.unwrap()
				.xpect_eq(Value::from(
					"undefined,undefined,undefined,undefined",
				));
		}
	}

	/// A script on another thread than the spare's has an engine of its own, and
	/// leaves the spare where it is.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn a_spare_is_left_to_its_own_thread() {
		let mut app = App::new();
		app.add_plugins((AsyncPlugin, SpareEnginePlugin));
		app.update();
		mark(&mut app);
		let world = app.world_mut();
		std::thread::scope(|scope| {
			scope
				.spawn(|| {
					let globals = EngineGlobals::new(&ScriptConfig::default());
					SpareEngine::take(world, globals)
						.unwrap()
						.bounded
						.with(|cx| cx.eval::<String, _>("typeof mark").unwrap())
				})
				.join()
				.unwrap()
		})
		.xpect_eq("undefined");
		is_ready(&app).xpect_true();
		// on a worker where the build has them
		app.world_mut()
			.run_async_then(|world| async move {
				Script::<(), Value>::new("1 + 1")
					.run((), world, &ScriptConfig::default())
					.await
			})
			.await
			.unwrap()
			.xpect_eq(Value::from(2));
	}

	/// A script recurses as far in an engine made ready elsewhere on the host's
	/// stack as in one made where it runs.
	#[beet_core::test]
	fn a_spare_has_its_whole_stack() {
		/// `func` run `frames` kilobytes or more down the stack.
		#[inline(never)]
		fn deeper<T>(frames: u32, func: impl FnOnce() -> T) -> T {
			let frame = core::hint::black_box([0u8; 1024]);
			let out = match frames {
				0 => func(),
				_ => {
					deeper(frames - 1, Box::new(func) as Box<dyn FnOnce() -> T>)
				}
			};
			core::hint::black_box(frame);
			out
		}
		let build = || {
			ScriptEngine::new(EngineGlobals::new(&ScriptConfig::default()))
				.unwrap()
		};
		// from one place, whatever the engine was built at
		let recurse = |engine: ScriptEngine| {
			engine.start(&ScriptLimits::default(), Box::new(|_, _| {}));
			engine.bounded.with(|cx| {
				cx.eval::<i32, _>(
					"(() => { let count = 0; \
					 const func = () => { count++; func() }; \
					 try { func() } catch (err) {} return count })()",
				)
				.unwrap()
			})
		};
		let here = recurse(build());
		(here > 0).xpect_true();
		recurse(deeper(40, build)).xpect_eq(here);
		let engine = build();
		deeper(40, || recurse(engine)).xpect_eq(here);
	}

	/// A script granted other globals than the last is given its own engine.
	#[beet_core::test]
	fn a_spare_has_the_globals_granted() {
		let mut app = App::new();
		app.add_plugins(SpareEnginePlugin);
		let all = EngineGlobals::new(&ScriptConfig::default());
		app.update();
		is_ready(&app).xpect_true();
		let quiet = EngineGlobals {
			console: false,
			..all
		};
		SpareEngine::take(app.world_mut(), quiet)
			.unwrap()
			.globals
			.xpect_eq(quiet);
		is_ready(&app).xpect_false();
	}
}
