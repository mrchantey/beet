//! The concrete `bx:event:<event>` handler: a `click` reaching an element runs each
//! of its `OnEvent { event: "click" }` children against the live world.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use std::collections::VecDeque;

/// Runs the `click` handlers of the entity a [`PointerDown`] reaches, once
/// per entity it propagates through, so a click on a button's label runs the
/// button's handler, none in an [`Inert`] subtree.
///
/// Each handler is an [`OnEvent`] child, its source read through
/// [`ElementTextQuery::script_source`] when it fires, so a handler loaded from
/// a saved scene runs as one authored in markup. What it may reach is the
/// host's own [`ScriptConfig`] when it carries one, so narrowing a button's
/// grant is an ordinary spread
/// (`<button bx:event:click=".." {ScriptConfig{write:["Document"]}}>`); absent one
/// it is [`ScriptConfig::default`], world-capable and unrestricted.
///
/// A page's scripts run one at a time ([`ScriptTurns`]), so of two elements a
/// click reaches the outer one reads what the inner wrote.
pub(super) fn run_click_scripts(
	ev: On<PointerDown>,
	inert: AncestorQuery<(), With<Inert>>,
	children: Query<&Children>,
	events: Query<&OnEvent>,
	text: ElementTextQuery,
	configs: Query<&ScriptConfig>,
	surfaces: SurfaceQuery,
	mut commands: Commands,
) {
	let host = ev.target;
	if inert.contains(host) {
		return;
	}
	let config = configs.get(host).cloned().unwrap_or_default();
	let root = surfaces.render_root(host);
	for handler in children.get(host).into_iter().flatten().filter(|child| {
		events
			.get(**child)
			.is_ok_and(|on_event| on_event.event == OnEvent::CLICK)
	}) {
		let turn = ScriptTurn {
			host,
			script: Script::new(ScriptBody::event(
				&text.script_source(*handler),
			)),
			config: config.clone(),
		};
		// queued rather than run inline: the evaluation needs the world, and
		// every `world` call it makes is served at a sync point.
		commands
			.queue(move |world: &mut World| ScriptTurns::push(world, root, turn));
	}
}

/// The event scripts a page has yet to run, on its
/// [render root](SurfaceQuery::render_root): one at a time in the order their
/// events came, so two clicks on a counter count twice. Each is stopped at its
/// own [`ScriptLimits::timeout`], the longest another waits on it.
#[derive(Default, Component)]
struct ScriptTurns {
	waiting: VecDeque<ScriptTurn>,
	/// Whether a task is running them.
	is_running: bool,
}

impl ScriptTurns {
	/// Run `turn` once every one before it has, nothing where the page is
	/// gone.
	fn push(world: &mut World, root: Entity, turn: ScriptTurn) {
		let Ok(mut page) = world.get_entity_mut(root) else {
			return;
		};
		let mut turns = page.entry::<Self>().or_default().into_mut();
		turns.waiting.push_back(turn);
		if !core::mem::replace(&mut turns.is_running, true) {
			world.run_async_local(move |world| Self::run(world, root));
		}
	}

	/// Run every script waiting on the page at `root`, one failing costing
	/// itself alone.
	async fn run(world: AsyncWorld, root: Entity) {
		while let Some(turn) =
			world.with(move |world| Self::next(world, root)).await
		{
			if let Err(err) = turn.run(world.clone()).await {
				world.handle_command_error::<Script>(err).await;
			}
		}
	}

	fn next(world: &mut World, root: Entity) -> Option<ScriptTurn> {
		let mut turns = world.get_mut::<Self>(root)?;
		let turn = turns.waiting.pop_front();
		turns.is_running = turn.is_some();
		turn
	}
}

/// One script an event at `host` runs.
struct ScriptTurn {
	host: Entity,
	script: Script<Value, Value>,
	config: ScriptConfig,
}

impl ScriptTurn {
	/// Run the script with the event as a value: its target now, room for a
	/// payload (a key, a form value) as more triggers are registered.
	async fn run(self, world: AsyncWorld) -> Result {
		let mut input = Map::default();
		input.insert("target", entity_id::encode(self.host));
		self.script
			.run(Value::Map(input), world, &self.config)
			.await
			.map(|_| ())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// Spawn `markup` under `doc` and return the element the observer is wired
	/// onto (the container's one content child).
	fn click_target(world: &mut World, doc: Entity, markup: &str) -> Entity {
		let body = BsxParser::body(world, markup).unwrap();
		let target = world.spawn_template(body).unwrap().id();
		world.entity_mut(target).insert(ChildOf(doc));
		world.update_local();
		target
	}

	/// Fire the trigger and drive the world until the script's evaluation has
	/// settled: the script is a task, and each of its `world` calls is one more
	/// round trip through the sync point.
	async fn click(world: &mut World, target: Entity) {
		world.entity_mut(target).trigger(PointerDown::new(target));
		AsyncRunner::settle_async_tasks(world).await;
	}

	/// The count a document holds at `path`.
	fn count(world: &World, doc: Entity, path: &str) -> i64 {
		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.read_field::<i64>(&FieldPath::parse(path))
			.unwrap()
	}

	/// The one-line counter, the whole point of the phase: a click reads and
	/// writes a document field without the markup ever naming a document, and
	/// without an `await`, since the source is an expression the wrapper returns.
	#[beet_core::test]
	async fn click_increments_a_document_field() {
		let mut world = world_ext::ui_world();
		let doc = world.spawn(Record::inline(value!({ "count": 0 }))).id();
		let button = click_target(
			&mut world,
			doc,
			r#"<button bx:event:click="target.with_field('count', count => count + 1)">+</button>"#,
		);
		click(&mut world, button).await;
		count(&world, doc, "count").xpect_eq(1);
		click(&mut world, button).await;
		count(&world, doc, "count").xpect_eq(2);
	}

	/// Clicks made together run in turn, each reading what the one before it
	/// wrote, one that throws costing itself alone.
	#[beet_core::test]
	async fn clicks_made_together_run_in_turn() {
		let mut world = world_ext::ui_world();
		RaisedErrors::record(&mut world);
		let doc = world
			.spawn(Record::inline(value!({ "count": 0, "last": "none" })))
			.id();
		let add = click_target(
			&mut world,
			doc,
			r#"<button bx:event:click="target.with_field('count', count => count + 1)">+</button>"#,
		);
		let throw = click_target(
			&mut world,
			doc,
			r#"<button bx:event:click="{ throw new Error('dropped'); }">x</button>"#,
		);
		for target in [add, throw, add, add] {
			world
				.entity_mut(target)
				.trigger(PointerDown::new(target));
		}
		AsyncRunner::settle_async_tasks(&mut world).await;
		count(&world, doc, "count").xpect_eq(3);
		RaisedErrors::take().xfmt_debug().xpect_contains("dropped");
	}

	/// An input event on an [`Inert`] subtree runs no handler: the preview a
	/// scene editor takes input on as selection behaves nothing.
	#[beet_core::test]
	async fn an_inert_click_runs_nothing() {
		let mut world = world_ext::ui_world();
		let doc = world
			.spawn((Inert, Record::inline(value!({ "count": 0 }))))
			.id();
		let button = click_target(
			&mut world,
			doc,
			r#"<button bx:event:click="target.with_field('count', count => count + 1)">+</button>"#,
		);
		click(&mut world, button).await;
		count(&world, doc, "count").xpect_eq(0);
	}

	/// `with_field` keeps the argument when the closure returns nothing, so a
	/// map or list field is edited in place rather than rebuilt.
	#[beet_core::test]
	async fn with_field_edits_a_map_in_place() {
		let mut world = world_ext::ui_world();
		let doc = world
			.spawn(Record::inline(
				value!({ "user": { "name": "ada", "age": 36 } }),
			))
			.id();
		let button = click_target(
			&mut world,
			doc,
			r#"<button bx:event:click="target.with_field('user', user => { user.name = 'ada lovelace' })">rename</button>"#,
		);
		click(&mut world, button).await;
		let doc = world.entity(doc).get::<Record>().unwrap();
		doc.read_field::<String>(&FieldPath::parse("user.name"))
			.unwrap()
			.xpect_eq("ada lovelace");
		// the untouched sibling survived, so the write was an edit not a replace
		doc.read_field::<i64>(&FieldPath::parse("user.age"))
			.unwrap()
			.xpect_eq(36);
	}

	/// The field helpers resolve as a display binding does, so a `bx:scope`
	/// between the host and its document prefixes the path.
	#[beet_core::test]
	async fn a_scope_prefixes_the_written_field() {
		let mut world = world_ext::ui_world();
		let doc = world.spawn(Record::default()).id();
		let button = click_target(
			&mut world,
			doc,
			r#"<div bx:scope="counter"><button bx:event:click="target.set_field('count', 7)">+</button></div>"#,
		)
		.xmap(|div| world.entity(div).get::<Children>().unwrap()[0]);
		click(&mut world, button).await;
		count(&world, doc, "counter.count").xpect_eq(7);
	}

	/// A `{ .. }` body is a block, where `await` is legal and needed: the pump
	/// stops the moment the script's own promise settles, so an unawaited call in
	/// a block is a write that never lands. A script is also the whole
	/// vocabulary, so this behavior (branch on the current value, write a string)
	/// is one nothing in rust knows about.
	#[beet_core::test]
	async fn a_multi_statement_script_runs_as_a_body() {
		let mut world = world_ext::ui_world();
		let doc = world
			.spawn(Record::inline(value!({ "status": "pending" })))
			.id();
		let button = click_target(
			&mut world,
			doc,
			r#"<button bx:event:click="{
				const status = await target.get_field('status');
				await target.set_field('status', status === 'done' ? 'pending' : 'done');
			}">ok</button>"#,
		);
		click(&mut world, button).await;
		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.read_field::<String>(&FieldPath::parse("status"))
			.unwrap()
			.xpect_eq("done");
		click(&mut world, button).await;
		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.read_field::<String>(&FieldPath::parse("status"))
			.unwrap()
			.xpect_eq("pending");
	}

	/// A handler is behavior, never content: the button renders its label
	/// alone.
	#[beet_core::test]
	fn a_handler_renders_as_nothing() {
		let mut world = world_ext::ui_world();
		let doc = world.spawn(Record::default()).id();
		let button = click_target(
			&mut world,
			doc,
			r#"<button bx:event:click="target.set_field('count', 7)">+</button>"#,
		);
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				&mut world,
				button,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
			.xpect_contains("+")
			.xnot()
			.xpect_contains("set_field");
	}

	/// A handler is data, so it survives a save and a reload and still runs,
	/// written explicitly as a `<script {OnEvent}>` child or as the
	/// `bx:event:click` that is sugar for one.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn a_handler_survives_a_save_and_a_reload() {
		for markup in [
			r#"<button>+<script bx:event:click>target.with_field('count', count => count + 1)</script></button>"#,
			r#"<button bx:event:click="target.with_field('count', count => count + 1)">+</button>"#,
		] {
			let mut world = world_ext::ui_world();
			let doc = world.spawn(Record::inline(value!({ "count": 0 }))).id();
			let button = click_target(&mut world, doc, markup);
			let bytes = TemplateSaver::new()
				.save_roots(&mut world, MediaType::Json, [button])
				.unwrap();
			bytes
				.as_utf8()
				.unwrap()
				.xref()
				.xpect_contains(DefId::of::<OnEvent>().as_str())
				.xpect_contains("with_field");

			let mut world = world_ext::ui_world();
			let doc = world.spawn(Record::inline(value!({ "count": 0 }))).id();
			let button = TemplateLoader::new(&mut world)
				.with_entity(doc)
				.load(&bytes)
				.unwrap()[0];
			click(&mut world, button).await;
			count(&world, doc, "count").xpect_eq(1);
		}
	}
}
