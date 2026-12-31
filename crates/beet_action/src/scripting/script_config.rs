//! What the host grants a running [`Script`]: world access, console, reach and
//! resources.
use crate::prelude::*;
use beet_core::prelude::*;

/// Everything a [`Script`] is granted, beside the program itself.
///
/// A `Script` is the program and this is the envelope: world access, console
/// access, the components the world bridge will address on its behalf, and the
/// resources it may consume. Non-generic, so a policy can be stamped on a
/// scripted entity, audited or edited without knowing the script's input and
/// output types, and an absent sibling is [`ScriptConfig::default`]: everything
/// on, open filters, default limits.
///
/// A toggle off means the global is simply absent, so a script touching it
/// throws an ordinary catchable `ReferenceError`. "Pure" is not a mode, it is
/// `world: false`.
///
/// The two filters are enforced at the bridge, per call, never in the script: a
/// read or an `entities` query checks [`read`](Self::read), a mutation checks
/// [`write`](Self::write), and a spawn checks every component it carries. A
/// refusal rejects the awaiting promise naming the identifier, so the script can
/// catch it.
///
/// Both halves are a [`GlobFilter`], so a pattern reaches a family of
/// components and an exclude carves one out of an otherwise open grant:
///
/// ```ignore
/// <script bx:run {ScriptConfig{read:["com.example.guestbook#*","Text"], write:["com.example.guestbook#*"]}}>
///   ..
/// </script>
/// ```
///
/// A rule reaches a component by any of its names (its def id, or a
/// registered component's short path), the last rule reaching it deciding.
/// So a human writes `"Name"` and the canonical `org.beet.vnd.bevyecs#name`
/// still passes, while an exclude cannot be sidestepped by spelling the same
/// component the other way: the component is tested, never the spelling.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ScriptConfig {
	/// Whether to install the `world` bridge global. Default true; false makes
	/// the script provably pure, with no `world` to reach for.
	pub world: bool,
	/// Whether to install the `console` global. Default true.
	pub console: bool,
	/// Components and resources the script may read. Empty includes read everything.
	pub read: GlobFilter,
	/// Components and resources the script may write. Empty includes write everything.
	pub write: GlobFilter,
	/// The resources this script may consume before it is cut off.
	pub limits: ScriptLimits,
}

impl Default for ScriptConfig {
	fn default() -> Self {
		Self {
			world: true,
			console: true,
			read: GlobFilter::default(),
			write: GlobFilter::default(),
			limits: ScriptLimits::default(),
		}
	}
}

impl ScriptConfig {
	/// The components no script may ever write, whatever a config says.
	///
	/// A script's grant is carried on the entity beside it, so a script that
	/// could write these could widen its own reach or turn itself into another
	/// kind of script: the sandbox would hold only until the first script asked
	/// it not to. This is a rule rather than a flag, so there is nothing to
	/// forget to set. A script's source, the [`Value`] of a script entity and
	/// its descendants, is guarded by entity rather than name, in
	/// [`WorldWrite`].
	///
	/// Matched by base name rather than by type: some carriers are generic (so
	/// their short path reads `OutcomeScript<Value, Value>`) and one of them
	/// ([`ExchangeScript`], the route marker) lives in `beet_router`, which
	/// depends on this crate. A runtime component that picks one of these names
	/// is refused too, which is the conservative direction.
	///
	/// [`ExchangeScript`]: https://docs.rs/beet_router
	pub const PROTECTED: [&str; 5] = [
		"ScriptConfig",
		"RunScript",
		"OnEvent",
		"OutcomeScript",
		"ExchangeScript",
	];

	/// A config reaching the named components, readable and writable.
	///
	/// The common case: a script that changes what it reads.
	pub fn new<S: AsRef<str>>(components: impl IntoIterator<Item = S>) -> Self {
		let components = components
			.into_iter()
			.map(|component| component.as_ref().to_string())
			.collect::<Vec<_>>();
		Self {
			read: GlobFilter::default().extend_include(&components),
			write: GlobFilter::default().extend_include(&components),
			..default()
		}
	}

	/// Narrow the writable set, leaving the readable set alone.
	pub fn with_write<S: AsRef<str>>(
		mut self,
		components: impl IntoIterator<Item = S>,
	) -> Self {
		self.write = GlobFilter::default().extend_include(
			components
				.into_iter()
				.map(|component| component.as_ref().to_string())
				.collect::<Vec<_>>(),
		);
		self
	}

	/// Refuse every write, whatever this config reads.
	///
	/// The observer's grip: a script that reads the scene to decide something,
	/// and has no business changing it. Spelled as an exclude of everything, so
	/// it is the same one mechanism rather than a second flag.
	pub fn read_only(mut self) -> Self {
		self.write = GlobFilter::default().with_exclude("*");
		self
	}

	/// Withhold the `world` global, leaving the script a pure transform.
	pub fn without_world(mut self) -> Self {
		self.world = false;
		self
	}

	/// Withhold the `console` global.
	pub fn without_console(mut self) -> Self {
		self.console = false;
		self
	}

	/// Set the resource ceilings the script runs under.
	pub fn with_limits(mut self, limits: ScriptLimits) -> Self {
		self.limits = limits;
		self
	}

	/// Check a resolved identifier against the readable set.
	///
	/// # Errors
	/// Errors naming the identifier when this config excludes it.
	pub fn assert_readable(&self, ident: &ComponentIdent) -> Result {
		match Self::passes(&self.read, ident) {
			true => Ok(()),
			false => bevybail!(
				"script may not read `{}`: its read filter is {}",
				ident.name,
				Self::describe(&self.read)
			),
		}
	}

	/// Check a resolved identifier against the writable set, and against the
	/// unconditional [`PROTECTED`](Self::PROTECTED) rule.
	///
	/// # Errors
	/// Errors naming the identifier when this config excludes it, or when it is
	/// one a script may never write.
	pub fn assert_writable(&self, ident: &ComponentIdent) -> Result {
		// generics are stripped so a carrier is refused under every
		// instantiation: `Script<Value, Value>` is a `Script`, and a runtime
		// component is refused by its def's name
		let protected = match &ident.short {
			Some(short) => {
				let base = short.split('<').next().unwrap_or(short.as_str());
				Self::PROTECTED.contains(&base)
			}
			None => Self::PROTECTED
				.iter()
				.any(|name| name.eq_ignore_ascii_case(ident.name.name())),
		};
		if protected {
			bevybail!(
				"no script may write `{}`: it is what grants the script its reach, \
so writing it would let a script widen its own",
				ident.name
			);
		}
		match Self::passes(&self.write, ident) {
			true => Ok(()),
			false => bevybail!(
				"script may not write `{}`: its write filter is {}",
				ident.name,
				Self::describe(&self.write)
			),
		}
	}

	/// A filter on one line, for the error a script reads back. A filter with no
	/// rules is the open grant it is.
	fn describe(filter: &GlobFilter) -> String {
		match filter.is_empty() {
			true => "everything".to_string(),
			false => filter.to_string(),
		}
	}

	/// Whether `ident` passes `filter`: the last rule matching any of its
	/// names (its def id, or a registered component's short path) decides,
	/// so the component is tested and never its spelling.
	fn passes(filter: &GlobFilter, ident: &ComponentIdent) -> bool {
		filter.passes_any(ident.names())
	}
}

/// The resource ceilings a [`Script`] runs under.
///
/// Every field is enforced by the embedded engine, which can interrupt and cap a
/// running script directly. A host-realm backend enforces what its host allows
/// and documents the rest as not provided: a browser's sandboxed worker is
/// stopped at its [`timeout`], for instance, where nothing caps its heap, so its
/// module doc states [`memory`] as an unenforced guarantee rather than pretending
/// otherwise.
///
/// [`timeout`]: Self::timeout
/// [`memory`]: Self::memory
#[derive(Debug, Clone, Copy, PartialEq, Eq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[reflect(Default)]
pub struct ScriptLimits {
	/// Wall-clock budget for the whole evaluation, including any microtasks it
	/// drains. Default 10s.
	pub timeout: Duration,
	/// Maximum bytes the engine may allocate. Default 128MB.
	pub memory: u64,
	/// Maximum interpreter stack in bytes, so runaway recursion becomes a
	/// catchable `RangeError` rather than a host stack overflow.
	///
	/// Default 256KB, over a hundred calls deep on a desktop and well within the
	/// 1MB of the smallest thread or page a script runs in. A board defaults to
	/// 32KB: a script runs on its main task, whose whole stack is 76KB on an
	/// M5CoreS3, so a larger limit would hard-fault before it raised.
	///
	/// Always set explicitly, never left to the engine default: QuickJS defaults
	/// to 1MB, exactly the wasm shadow-stack size, and its `stack_top - 1MB`
	/// arithmetic wraps there, disabling stack checking entirely.
	pub stack: u32,
}

impl Default for ScriptLimits {
	fn default() -> Self {
		Self {
			timeout: Duration::from_secs(10),
			memory: 128 * 1024 * 1024,
			stack: if cfg!(target_os = "none") {
				32 * 1024
			} else {
				256 * 1024
			},
		}
	}
}

#[cfg(all(test, feature = "scripting"))]
mod test {
	use crate::prelude::*;
	use crate::scripting::dynamic::test_ext::*;
	use beet_core::prelude::*;

	/// Resolve `ident` and check it against `config`, the shape every write
	/// takes.
	fn writable(config: &ScriptConfig, ident: &str) -> Result {
		let mut world = test_world();
		config.assert_writable(&ComponentIdent::resolve(&mut world, ident)?)
	}

	/// The read half of [`writable`].
	fn readable(config: &ScriptConfig, ident: &str) -> Result {
		let mut world = test_world();
		config.assert_readable(&ComponentIdent::resolve(&mut world, ident)?)
	}

	#[beet_core::test]
	fn a_default_config_allows_everything() {
		writable(&ScriptConfig::default(), "Name").unwrap();
		readable(&ScriptConfig::default(), "Name").unwrap();
	}

	#[beet_core::test]
	fn a_declared_config_allows_what_it_names() {
		writable(&ScriptConfig::new(["Name"]), "Name").unwrap();
	}

	/// The config is written the way a human writes it, and a read hands the
	/// script the canonical def id, so a script writing back the key it read
	/// must be allowed. This is the trap plain string comparison walks into.
	#[beet_core::test]
	fn a_short_path_config_permits_the_def_id() {
		writable(&ScriptConfig::new(["Name"]), "org.beet.vnd.bevyecs#name")
			.unwrap();
	}

	#[beet_core::test]
	fn a_def_id_config_permits_the_short_path() {
		writable(&ScriptConfig::new(["org.beet.vnd.bevyecs#name"]), "Name")
			.unwrap();
	}

	#[beet_core::test]
	fn a_glob_reaches_a_family() {
		let mut world = test_world();
		DynamicComponents::register(
			&mut world,
			"com.example.guestbook#visits",
			ValueSchema::Any,
		)
		.unwrap();
		ScriptConfig::new(["com.example.guestbook#*"])
			.assert_writable(
				&ComponentIdent::resolve(
					&mut world,
					"com.example.guestbook#visits",
				)
				.unwrap(),
			)
			.unwrap();
	}

	/// An exclude carves one component out of an otherwise open grant, and
	/// applies under every name that component answers to.
	#[beet_core::test]
	fn an_exclude_holds_under_either_name() {
		let config = ScriptConfig {
			write: GlobFilter::default().with_exclude("*#name"),
			..default()
		};
		writable(&config, "Name")
			.unwrap_err()
			.to_string()
			.xpect_contains("may not write `org.beet.vnd.bevyecs#name`");
		writable(&config, "org.beet.vnd.bevyecs#name").unwrap_err();
	}

	#[beet_core::test]
	fn narrowing_writes_keeps_reads() {
		let config = ScriptConfig::new(["Name", "com.example.game#health"])
			.with_write(["com.example.game#health"]);
		readable(&config, "Name").unwrap();
		writable(&config, "Name")
			.unwrap_err()
			.to_string()
			.xpect_contains("may not write");
	}

	#[beet_core::test]
	fn read_only_refuses_every_write() {
		let config = ScriptConfig::new(["Name"]).read_only();
		readable(&config, "Name").unwrap();
		writable(&config, "Name").unwrap_err();
	}

	/// The self-protection rule holds against the most open config there is,
	/// because it is a rule and not a filter.
	#[beet_core::test]
	fn no_config_can_grant_a_write_to_itself() {
		let mut world = test_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<ScriptConfig>();
		ScriptConfig::default()
			.assert_writable(
				&ComponentIdent::resolve(&mut world, "ScriptConfig").unwrap(),
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("no script may write");
	}

	/// The same rule guards what makes an entity a script, so a script
	/// cannot turn itself into another kind.
	#[beet_core::test]
	fn no_config_can_grant_a_write_to_a_script_carrier() {
		let mut world = test_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<RunScript>();
		ScriptConfig::default()
			.assert_writable(
				&ComponentIdent::resolve(
					&mut world,
					RunScript::short_type_path(),
				)
				.unwrap(),
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("no script may write");
	}

	/// A script's source is its entity's `Value` and its descendants', so no
	/// grant reaches them: a script cannot rewrite what runs next time.
	#[beet_core::test]
	fn no_config_can_grant_a_write_to_a_script_source() {
		let mut world = test_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Value>();
		let script = world.spawn((RunScript, children![Value::from("1")])).id();
		let source = world.entity(script).get::<Children>().unwrap()[0];
		WorldWrite::insert(
			&mut world,
			source,
			DefId::of::<Value>().as_str(),
			Value::from("2"),
			&ScriptConfig::default(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("a script's source");
		// a text node outside any script stays writable
		let text = world.spawn(Value::from("a")).id();
		WorldWrite::insert(
			&mut world,
			text,
			DefId::of::<Value>().as_str(),
			Value::from("b"),
			&ScriptConfig::default(),
		)
		.unwrap();
	}

	/// A runtime component that picks a protected name is refused too, which is
	/// the conservative direction: the rule is on the name, not the type.
	#[beet_core::test]
	fn a_runtime_component_cannot_take_a_protected_name() {
		let mut world = test_world();
		DynamicComponents::register(
			&mut world,
			"com.example.game#scriptConfig",
			ValueSchema::Any,
		)
		.unwrap();
		writable(&ScriptConfig::default(), "com.example.game#scriptConfig")
			.unwrap_err();
	}
}
