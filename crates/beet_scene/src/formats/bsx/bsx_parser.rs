//! [`BsxParser`], markup as a scene body.
use super::lower::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Reads BSX, HTML and XML as a [`SceneBody`], each in the dialect its media
/// type names ([`BsxParseConfig::from_media_type`]): BSX the full grammar,
/// HTML the same with the BSX surface off, XML markup exactly as written.
///
/// The syntax tree between is [`BsxNode::parse_document`]'s, for a tool that
/// stops there.
///
/// It carries the [`BsxDirectives`] a document's `bx:` keys rewrite by, which
/// markdown's embedded markup reads from the registered parser too, so the
/// two read one set.
#[derive(Debug, Clone, Default)]
pub struct BsxParser {
	directives: BsxDirectives,
}

impl BsxParser {
	/// The directives this parser rewrites by.
	pub fn directives(&self) -> &BsxDirectives { &self.directives }

	/// The directives this parser rewrites by, to register more.
	pub fn directives_mut(&mut self) -> &mut BsxDirectives {
		&mut self.directives
	}

	/// Lower a document's nodes to a body, its directives rewritten first. A
	/// document with one root element is that element, see the `lower` module
	/// docs.
	pub fn lower(
		nodes: Vec<BsxNode>,
		parsers: &DocParsers,
	) -> Result<ParsedDocument> {
		Self::lower_nodes(nodes, LowerRoot::Document, parsers)
	}

	/// Lower a document whose root is the document rather than an element of
	/// it, ie markdown: the root holds `root` and every node is its child.
	pub fn lower_container(
		nodes: Vec<BsxNode>,
		root: EntityBody,
		parsers: &DocParsers,
	) -> Result<ParsedDocument> {
		Self::lower_nodes(nodes, LowerRoot::Container(root), parsers)
	}

	/// A document invoking the template `name` names and nothing else, its
	/// root the document rather than what the template builds.
	///
	/// ## Errors
	/// Errors when `name` is no registered template, where markup would hold
	/// the tag unregistered.
	pub fn invoking(world: &World, name: &str) -> Result<SceneBody> {
		let parsers = DocParsers::of(world);
		let registered = parsers
			.def_ids()
			.resolve_key(&parsers.types().read(), name)?
			.is_some_and(|registration| {
				registration.data::<ReflectTemplate>().is_some()
			});
		if !registered {
			bevybail!("no template named `{name}` is registered");
		}
		Self::lower_container(
			vec![BsxNode::Element(BsxElement::new(
				name,
				Vec::new(),
				Vec::new(),
			))],
			EntityBody::default(),
			&parsers,
		)?
		.body
		.xok()
	}

	/// Spawn `markup`, a `.bsx` document ([`body`](Self::body)), answering
	/// its root.
	pub fn spawn(world: &mut World, markup: &str) -> Result<Entity> {
		let body = Self::body(world, markup)?;
		world.spawn_template(body)?.id().xok()
	}

	/// Spawn `markup` held [`Inert`], so no verb it declares starts, refusing
	/// it where any tag or spread loads [`Unregistered`], naming each: the
	/// check that a document loads whole under `world`'s registrations, ie a
	/// downstream crate's example under its plugin, since a load alone is
	/// quiet about what it cannot resolve.
	///
	/// ## Errors
	///
	/// Errors when `markup` fails to parse or build, or holds an
	/// unregistered tag or spread.
	pub fn spawn_checked(world: &mut World, markup: &str) -> Result<Entity> {
		let body = Self::body(world, markup)?;
		let root = world.spawn(Inert).id();
		world.entity_mut(root).insert_template(body)?;
		world.with_state::<UnregisteredQuery, _>(|query| query.refuse(root))?;
		root.xok()
	}

	/// `markup` as a `.bsx` document, lowered as `world`'s registry reads it.
	pub fn body(world: &World, markup: &str) -> Result<SceneBody> {
		let bytes = MediaBytes::new_bsx(markup);
		match Self::default().parse(&bytes, &DocParsers::of(world)) {
			Ok(document) => document.body.xok(),
			Err(error) => Err(error.locate(&bytes, None).into()),
		}
	}
}

impl DocParser for BsxParser {
	fn media_types(&self) -> Vec<MediaType> {
		BsxParseConfig::MEDIA_TYPES.to_vec()
	}

	/// An entity for each tag, each attribute and each text.
	const MEMORY_PER_BYTE: u64 = 96;

	fn parse(
		&mut self,
		bytes: &MediaBytes,
		parsers: &DocParsers,
	) -> Result<ParsedDocument, ParseError> {
		let media_type = bytes.media_type();
		let config =
			BsxParseConfig::from_media_type(media_type).ok_or_else(|| {
				ParseError::UnsupportedType {
					unsupported: media_type.clone(),
					supported: BsxParseConfig::MEDIA_TYPES.to_vec(),
				}
			})?;
		let nodes = BsxNode::parse_document(bytes.as_utf8()?, &config)?;
		// xml resolves nothing: every element is markup as written
		match config.is_xml() {
			true => Self::lower_markup(&nodes),
			false => Self::lower(nodes, parsers),
		}?
		.xok()
	}
}

impl Installer for BsxParser {
	fn install(self, app: &mut App) { DocParsers::register_on(app, self); }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn spawn_checked_refuses_an_unregistered_tag() {
		BsxParser::spawn_checked(
			&mut ScenePlugin::world(),
			"<div><NoSuchThing/></div>",
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("NoSuchThing");
	}

	#[beet_core::test]
	fn spawn_checked_passes_a_registered_document() {
		let mut world = ScenePlugin::world();
		let root = BsxParser::spawn_checked(&mut world, "<div><p>hi</p></div>")
			.unwrap();
		world.entity(root).contains::<Inert>().xpect_true();
	}

	#[derive(Event, Reflect)]
	struct Rang;
	#[derive(Event, Reflect)]
	struct Knocked;

	/// A generic spread names its instantiation, so `{RunOn<Rang>}` resolves
	/// where the bare base name is ambiguous.
	#[beet_core::test]
	fn spawn_checked_resolves_a_generic_instantiation() {
		use beet_action::prelude::*;
		let mut app = App::new();
		app.add_plugins((ScenePlugin, ActionPlugin))
			.install_types::<(RunOn<Rang>, RunOn<Knocked>)>();
		let world = app.world_mut();
		let root = BsxParser::spawn_checked(world, "<Sequence {RunOn<Rang>}/>")
			.unwrap();
		world
			.query_filtered::<(), With<RunOn<Rang>>>()
			.iter(world)
			.count()
			.xpect_eq(1);
		world.entity(root).contains::<Inert>().xpect_true();
	}

	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Pose {
		x: i64,
	}

	/// A `Log`'s value binds another entity's component, so a scene logs
	/// live state with no leaf of its own.
	#[beet_core::test]
	fn log_binds_a_component_value() {
		use beet_action::prelude::*;
		let mut app = App::new();
		app.add_plugins((ScenePlugin, RecordPlugin, ActionPlugin))
			.register_type::<Pose>();
		let world = app.world_mut();
		BsxParser::spawn(
			world,
			r#"<Entity><Entity bx:ref="robot" {Pose{x:3}}/><Log message="pose" value=$entity:robot/Pose/></Entity>"#,
		)
		.unwrap();
		world.update_local();
		world
			.query_once::<&Log>()
			.first()
			.and_then(|log| log.value.clone())
			.map(|value| value.to_json_string())
			.xpect_eq(Some(r#"{"x":3}"#.to_string()));
	}

	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Robot;

	/// A place naming a component rather than a `bx:ref` binds its nearest
	/// holder, so a scene loaded beneath a robot logs the robot's state.
	#[beet_core::test]
	fn log_binds_an_ancestor_by_component() {
		use beet_action::prelude::*;
		let mut app = App::new();
		app.add_plugins((ScenePlugin, RecordPlugin, ActionPlugin))
			.register_type::<Pose>()
			.register_type::<Robot>();
		let world = app.world_mut();
		let robot = world.spawn((Robot, Pose { x: 5 })).id();
		let scene = BsxParser::spawn(
			world,
			r#"<Log message="pose" value=$entity:Robot/Pose/>"#,
		)
		.unwrap();
		world.entity_mut(scene).insert(ChildOf(robot));
		world.update_local();
		world
			.query_once::<&Log>()
			.first()
			.and_then(|log| log.value.clone())
			.map(|value| value.to_json_string())
			.xpect_eq(Some(r#"{"x":5}"#.to_string()));
	}

	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct LeftWheel;

	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct RightWheel;

	/// Components joined by `/` step up to the nearest holder of the first,
	/// then down to the one holder of each next, so a scene loaded beneath a
	/// robot logs one wheel beside it, and follows it as it changes.
	#[beet_core::test]
	fn log_binds_a_descendant_by_component() {
		use beet_action::prelude::*;
		let mut app = App::new();
		app.add_plugins((ScenePlugin, RecordPlugin, ActionPlugin))
			.register_type::<Pose>()
			.register_type::<Robot>()
			.register_type::<LeftWheel>()
			.register_type::<RightWheel>();
		let world = app.world_mut();
		let robot = world.spawn(Robot).id();
		let left = world.spawn((LeftWheel, Pose { x: 1 }, ChildOf(robot))).id();
		world.spawn((RightWheel, Pose { x: 2 }, ChildOf(robot)));
		let scene = BsxParser::spawn(
			world,
			r#"<Log message="left" value=$entity:Robot/LeftWheel/Pose/>"#,
		)
		.unwrap();
		world.entity_mut(scene).insert(ChildOf(robot));
		let logged = |world: &mut World| {
			world
				.query_once::<&Log>()
				.first()
				.and_then(|log| log.value.clone())
				.map(|value| value.to_json_string())
		};
		world.update_local();
		logged(world).xpect_eq(Some(r#"{"x":1}"#.to_string()));
		world.entity_mut(left).insert(Pose { x: 7 });
		world.update_local();
		logged(world).xpect_eq(Some(r#"{"x":7}"#.to_string()));
	}

	/// A step matching several descendants resolves nothing, rather than
	/// guessing between them.
	#[beet_core::test]
	fn an_ambiguous_step_binds_nothing() {
		use beet_action::prelude::*;
		let mut app = App::new();
		app.add_plugins((ScenePlugin, RecordPlugin, ActionPlugin))
			.register_type::<Pose>()
			.register_type::<Robot>();
		let world = app.world_mut();
		let robot = world.spawn(Robot).id();
		world.spawn((Pose { x: 1 }, ChildOf(robot)));
		world.spawn((Pose { x: 2 }, ChildOf(robot)));
		let scene = BsxParser::spawn(
			world,
			r#"<Log message="pose" value=$entity:Robot/Pose/Pose/>"#,
		)
		.unwrap();
		world.entity_mut(scene).insert(ChildOf(robot));
		world.update_local();
		world
			.query_once::<&Log>()
			.first()
			.and_then(|log| log.value.clone())
			.xpect_none();
	}

	/// A field bound to a launch param.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Host {
		name: String,
	}

	/// A `$param:` binding's `=init` is its field's value from spawn, before
	/// the binding first syncs, and stays it while the flag is absent, as a
	/// tag's attribute and as a spread's field.
	#[beet_core::test]
	fn a_param_default_holds_from_spawn() {
		for markup in [
			r#"<Host name=$param:host="example.com"/>"#,
			r#"<Entity {Host{name:$param:host="example.com"}}/>"#,
		] {
			let mut app = App::new();
			app.add_plugins((ScenePlugin, RecordPlugin))
				.register_type::<Host>()
				.insert_resource(LaunchParams::parse(""));
			let world = app.world_mut();
			BsxParser::spawn(world, markup).unwrap();
			world.flush();
			let name =
				|world: &mut World| world.query_once::<&Host>()[0].name.clone();
			name(world).xpect_eq("example.com");
			world.update_local();
			name(world).xpect_eq("example.com");
		}
	}
}
