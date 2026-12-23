//! Launch-param binding: a param of the request this process launched with,
//! mirrored into a co-located [`Value`], so a scene's component field reads a
//! flag with no Rust.
//!
//! A `<FeedGenerator hostname=$param:hostname/>` launched with
//! `--hostname=feed.example.com` lowers to an attribute entity carrying a
//! [`ParamRef`] beside the sink of `FeedGenerator.hostname`:
//! [`sync_param_bindings`] writes `feed.example.com` into its [`Value`],
//! and the sink coerces it into the field as a quoted attribute would be. An
//! absent param writes its `=init` default where the binding has one
//! (`$param:hostname="example.com"`), else nothing, so the field keeps its
//! authored or default value. A binding inside a list replaces its item alone,
//! ie `args=["build", $param:board="alvik"]`, its `=init` required since a
//! list holds a value at every index. Each binding is declared on its
//! document's root, so `--help` lists it and a strict server accepts it
//! (beet_net's `ServerPlugin`).

use crate::prelude::*;

/// The params of the request this process launched with, less the launch
/// only knobs the launch consumed ([`BootstrapConfig::strip`]), read by every
/// [`ParamRef`].
///
/// Read from argv on the first sync a [`ParamRef`] needs it, the one ambient
/// read, made at the process boundary; insert one to launch a world by hand,
/// ie a test.
#[derive(Debug, Default, Clone, PartialEq, Deref, Resource)]
pub struct LaunchParams(pub RequestParams);

impl LaunchParams {
	/// The launch params of this process.
	pub fn from_env() -> Self {
		let mut params = CliArgs::parse_env().params;
		BootstrapConfig::strip(&mut params);
		Self(params)
	}

	/// The launch params `args` would give, ie `--filter=bevy`.
	pub fn parse(args: &str) -> Self {
		let mut params = CliArgs::parse(args).params;
		BootstrapConfig::strip(&mut params);
		Self(params)
	}

	/// The value of the last occurrence of the param `key` names, in either
	/// spelling (`display_name`, `display-name`): its text, or `true` for a
	/// bare flag. `None` for an absent or removed one.
	pub fn value(&self, key: &str) -> Option<Value> {
		self.0
			.iter()
			.rev()
			.find(|entry| field_name_ext::same_key(key, &entry.key))
			.and_then(|entry| match &entry.input {
				ParamInput::Text(text) | ParamInput::Json(text) => {
					Some(Value::Str(text.clone()))
				}
				ParamInput::Bare => Some(Value::Bool(true)),
				ParamInput::Remove => None,
			})
	}
}

/// Binds this entity's [`Value`] to the launch param `key`, one way: the
/// `$param:key` binding.
///
/// Co-locate a sink, ie a [`ReflectFieldRef`] to a component field, which
/// the lowering of a bound field places beside it.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ParamRef {
	/// The param's field name, ie `filter` for `--filter`.
	pub key: SmolStr,
	/// The value written while the param is absent, the binding's `=init`,
	/// listed by `--help`.
	#[cfg_attr(feature = "serde", serde(default))]
	pub default: Option<Value>,
}

/// A launch binding follows the launch in a live world.
#[cfg(feature = "serde")]
impl NeedsRuntime for ParamRef {}

impl ParamRef {
	/// Bind to the launch param `key`.
	///
	/// # Errors
	/// Errors when `key` is not a field name, ie `display_name`.
	pub fn new(key: impl Into<SmolStr>) -> Result<Self> {
		let key = key.into();
		field_name_ext::assert_valid(&key)?;
		Self { key, default: None }.xok()
	}

	/// Write `value` while the param is absent.
	pub fn with_default(mut self, value: impl Into<Value>) -> Self {
		self.default = Some(value.into());
		self
	}
}

/// Write each [`ParamRef`]'s launch param into its [`Value`] as it is added,
/// and again whenever the [`LaunchParams`] change, an absent param writing
/// its default, or leaving the [`Value`] alone with none.
pub(crate) fn sync_param_bindings(world: &mut World) {
	let added = world
		.query_filtered::<(), Added<ParamRef>>()
		.iter(world)
		.next()
		.is_some();
	if !added
		&& world
			.get_resource_ref::<LaunchParams>()
			.is_none_or(|params| !params.is_changed())
	{
		return;
	}
	if !world.contains_resource::<LaunchParams>() {
		world.insert_resource(LaunchParams::from_env());
	}
	let params = world.resource::<LaunchParams>().clone();
	let mut bindings = world.query::<(&ParamRef, &mut Value)>();
	for (binding, mut value) in bindings.iter_mut(world) {
		if let Some(param) = params
			.value(&binding.key)
			.or_else(|| binding.default.clone())
		{
			value.set_if_neq(param);
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[derive(Debug, Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Filter {
		text: Option<String>,
		limit: u32,
	}

	/// A world launched with `args`, binding `Filter.text` to `$param:filter`
	/// and `Filter.limit` to `$param:limit`.
	fn launch(args: &str) -> (World, Entity) {
		let mut world = RecordPlugin::world();
		world
			.resource_mut::<AppTypeRegistry>()
			.write()
			.register::<Filter>();
		world.insert_resource(LaunchParams::parse(args));
		let filter = world.spawn(Filter::default()).id();
		for field in ["text", "limit"] {
			world.spawn((
				Value::default(),
				ParamRef::new(if field == "text" { "filter" } else { field })
					.unwrap(),
				ReflectFieldRef::of::<Filter>(field)
					.unwrap()
					.with_target(filter)
					.as_sink(),
			));
		}
		world.update_local();
		(world, filter)
	}

	#[crate::test]
	fn binds_a_launch_param() {
		let (world, filter) = launch("--filter=bevy --limit=7");
		let filter = world.entity(filter).get::<Filter>().unwrap();
		filter.text.clone().xpect_eq(Some("bevy".to_string()));
		filter.limit.xpect_eq(7);
	}

	#[crate::test]
	fn an_absent_param_keeps_the_default() {
		let (world, filter) = launch("--limit=7");
		world
			.entity(filter)
			.get::<Filter>()
			.unwrap()
			.text
			.clone()
			.xpect_none();
	}

	/// `Filter.text` bound to `$param:filter="rust"`, launched with `args`.
	fn launch_with_default(args: &str) -> Option<String> {
		let mut world = RecordPlugin::world();
		world
			.resource_mut::<AppTypeRegistry>()
			.write()
			.register::<Filter>();
		world.insert_resource(LaunchParams::parse(args));
		let filter = world.spawn(Filter::default()).id();
		world.spawn((
			Value::default(),
			ParamRef::new("filter").unwrap().with_default("rust"),
			ReflectFieldRef::of::<Filter>("text")
				.unwrap()
				.with_target(filter)
				.as_sink(),
		));
		world.update_local();
		world.entity(filter).get::<Filter>().unwrap().text.clone()
	}

	#[crate::test]
	fn an_absent_param_writes_its_default() {
		launch_with_default("").xpect_eq(Some("rust".to_string()));
		launch_with_default("--filter=bevy").xpect_eq(Some("bevy".to_string()));
	}

	#[crate::test]
	fn reads_either_spelling() {
		LaunchParams::parse("--display-name=Alf")
			.value("display_name")
			.xpect_eq(Some(Value::str("Alf")));
		LaunchParams::parse("--watch").value("watch").xpect_none();
		LaunchParams::parse("--verbose")
			.value("verbose")
			.xpect_eq(Some(Value::Bool(true)));
	}
}
