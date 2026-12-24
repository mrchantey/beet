//! [`ScriptRecord`]: a record, what a drawing script answers of an input,
//! answered again as it changes.
use super::script_call::ScriptCall;
use super::script_call::ScriptCaller;
use beet_core::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// Its entity's [`Record`], what a drawing script answers of `input`
/// ([`DrawingScript::answer`]), answered again as the input changes.
///
/// ```html
/// <SeedFile path="design/logo/default.json">
/// 	<div {ScriptRecord{src:"scripts/logo.js", call:"BeetLogo.parts", input:$record}}>
/// 		<Instance document="design/LogoSplash.bsx" props=$record/>
/// 	</div>
/// </SeedFile>
/// ```
///
/// The call is handed `input` as its `props`, beside `fills` (literal) and
/// each of `resources`, read as [`ScriptPicture`] reads them. A binding
/// valuing `input` reads the record above its entity ([`RecordProducer`]),
/// since its own is the answer, which anything beneath reads as it reads any
/// record, ie an instance by `props=$record`. A null input is none yet and
/// calls nothing.
///
/// The entity is [`Loading`] until its first answer lands and while each
/// later call runs, so a settle and a bake wait for it. A change to the
/// input, a named resource or this declaration calls again, coalesced as a
/// [`ScriptPicture`] is: at most one call in flight and one queued behind
/// it, the newest. A call that throws marks the record with a
/// [`RecordFailure`], keeping what it last answered.
///
/// [`DrawingScript::answer`]: beet_action::prelude::DrawingScript::answer
/// [`ScriptPicture`]: super::script_picture::ScriptPicture
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, NeedsRuntime)]
#[require(Record, RecordProducer, Loading, ScriptCall)]
#[component(on_add = ScriptRecord::on_add)]
pub struct ScriptRecord {
	/// The drawing script, a file of the package.
	pub src: DocPath,
	/// The function the script answers with, ie `BeetLogo.parts`.
	pub call: SmolStr,
	/// The resources the script is handed, each by a short or full type path.
	#[reflect(default)]
	pub resources: Vec<ReflectName>,
	/// The value the call is handed as its `props`, null for none yet.
	#[reflect(default)]
	pub input: Value,
}

/// Registers the record and its calls, made in each [`RecordSync`] pass
/// once the bindings valuing its input have synced.
impl TypeInstaller for ScriptRecord {
	fn install(app: &mut App) {
		app.install_types::<AsyncPlugin>()
			.register_type::<Self>()
			.add_systems(
				RecordSync,
				ScriptCall::recall::<Self>
					.run_if(any_with_component::<Self>)
					.in_set(RecordSyncSet::Apply),
			);
	}
}

/// It calls again as its input changes, and its answer is a record of the
/// page's own making, so a page needs a full runtime only where something
/// feeds it.
impl NeedsRuntime for ScriptRecord {
	fn need(&self) -> RuntimeNeed { RuntimeNeed::NEVER }
	fn follows(&self) -> bool { true }
}

impl ScriptCaller for ScriptRecord {
	fn src(&self) -> &DocPath { &self.src }
	fn call(&self) -> &SmolStr { &self.call }
	fn resources(&self) -> &[ReflectName] { &self.resources }

	fn props(
		&self,
		_world: &mut World,
		_entity: Entity,
	) -> Result<Option<Value>> {
		match &self.input {
			Value::Null => None,
			input => Some(input.clone()),
		}
		.xok()
	}

	fn started(world: &mut World, entity: Entity) {
		if let Ok(mut entity) = world.get_entity_mut(entity) {
			entity.insert(Loading::InFlight);
		}
	}

	/// The answer as the record, or its failure marked on it.
	fn land(world: &mut World, entity: Entity, answer: Result<Value>) {
		let src = world
			.get::<Self>(entity)
			.map(|declaration| declaration.src.clone());
		let Ok(mut entity) = world.get_entity_mut(entity) else {
			return;
		};
		Loading::clear_on(&mut entity);
		match answer {
			Ok(value) => {
				entity.remove::<RecordFailure>();
				match entity.get_mut::<Record>() {
					Some(mut record) if record.value != value => {
						record.value = value;
					}
					Some(_) => {}
					None => {
						entity.insert(Record::inline(value));
					}
				}
			}
			Err(err) => {
				warn!("{err}");
				let Some(src) = src else { return };
				entity.insert(RecordFailure::new(
					RecordId::inline(src, vec![EntityKey::ROOT]),
					Owner::Package,
					RecordFailureKind::Invalid,
					err,
				));
			}
		}
	}
}

impl ScriptRecord {
	/// Ask for the first answer once the declaration has landed, so a world
	/// that never updates calls a literal input.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		let entity = cx.entity;
		world.commands().queue(move |world: &mut World| {
			ScriptCall::request::<Self>(world, entity)
		});
	}
}

#[cfg(all(test, feature = "quickjs", feature = "scene"))]
mod test {
	use super::*;
	use crate::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;
	use bevy::platform::sync::Arc;
	use core::sync::atomic::AtomicUsize;
	use core::sync::atomic::Ordering;

	/// A beetmania recipe, what a badge is answered of.
	const RECIPE: &str = r#"<StringField name="title" default="Beetmania"/>
<U32Field name="beets" default=1/>"#;

	/// The badge, its props a recipe's answer.
	const BADGE: &str = r#"<StringField name="label" default="Waiting"/>
<U32Field name="count"/>
<p>{$prop:label}</p><span>{$prop:count} slices</span>"#;

	/// Answers a recipe's badge, two slices to a beet, or throws.
	const SCRIPT: &str = "const Badge = { props: (input) => ({ label: input.props.title.toUpperCase(), count: input.props.beets * 2 }), broken: () => { throw new Error('no beets to slice'); } };";

	/// The published borscht recipe.
	const BORSCHT: &str = r#"{"schema": {"Ref": {"Document": "Recipe.bsx"}}, "value": {"title": "Borscht", "beets": 4}}"#;

	/// A badge whose props are the record a `ScriptRecord` answers of
	/// `input`.
	fn badge(call: &str, input: &str) -> String {
		format!(
			r#"<div {{ScriptRecord{{src:"scripts/badge.js", call:"{call}", input:{input}}}}}><Instance document="Badge.bsx" props=$record/></div>"#
		)
	}

	/// A world built from a package whose entry's `<main>` holds `body`,
	/// its root holding `record` when given, unsettled.
	async fn package(body: &str, record: Option<Value>) -> (World, Entity) {
		let mut app = world_ext::ui_app();
		app.install_types::<AsyncPlugin>()
			.install_types::<StorePlugin>()
			.install_types::<SceneStorePlugin>()
			.install_types::<ScriptRecord>();
		let mut world = core::mem::take(app.world_mut());
		let store = BlobStore::temp();
		for (path, text) in [
			("main.bsx", format!("<main>{body}</main>")),
			("Recipe.bsx", RECIPE.to_string()),
			("Badge.bsx", BADGE.to_string()),
			("scripts/badge.js", SCRIPT.to_string()),
			("recipe/borscht.json", BORSCHT.to_string()),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), text)
				.await
				.unwrap();
		}
		let root = world.spawn(store.clone()).id();
		if let Some(record) = record {
			world.entity_mut(root).insert(Record::inline(record));
		}
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&store,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await
			.unwrap();
		(world, root)
	}

	/// [`package`], settled by updating it.
	async fn settled(body: &str, record: Option<Value>) -> (World, Entity) {
		let (mut world, root) = package(body, record).await;
		TemplatePending::settle_owned(&mut world).await;
		(world, root)
	}

	fn html(world: &mut World, root: Entity) -> String {
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// The entity the `ScriptRecord` sits on.
	fn declaration(world: &mut World) -> Entity {
		world
			.query_filtered::<Entity, With<ScriptRecord>>()
			.single(world)
			.unwrap()
	}

	/// Before its first answer the record holds nothing, so an instance
	/// reading it reads its defaults, as one reading any record still
	/// arriving does: here its input's record never arrives.
	#[beet_core::test]
	async fn reads_its_defaults_before_the_first_answer() {
		let (mut world, root) =
			package(&badge("Badge.props", "$record:recipe"), None).await;
		world.run_schedule(RecordSync);
		html(&mut world, root).xpect_contains("<p>Waiting</p>");
		let entity = declaration(&mut world);
		world.get::<Loading>(entity).xpect_some();
	}

	#[beet_core::test]
	async fn answers_a_literal_input() {
		let (mut world, root) = settled(
			&badge("Badge.props", "{title:\"Borscht\", beets:1}"),
			None,
		)
		.await;
		html(&mut world, root)
			.xpect_contains("<p>BORSCHT</p>")
			.xpect_contains("<span>2 slices</span>");
		let entity = declaration(&mut world);
		world.get::<Loading>(entity).xpect_none();
		world.get::<RecordFailure>(entity).xpect_none();
	}

	#[beet_core::test]
	async fn answers_a_bound_input_again_as_it_changes() {
		let (mut world, root) = settled(
			&badge("Badge.props", "$record:recipe"),
			Some(value!({ "recipe": { "title": "Borscht", "beets": 2 } })),
		)
		.await;
		html(&mut world, root).xpect_contains("<span>4 slices</span>");
		world.get_mut::<Record>(root).unwrap().value =
			value!({ "recipe": { "title": "Kvass", "beets": 5 } });
		TemplatePending::settle_owned(&mut world).await;
		html(&mut world, root)
			.xpect_contains("<p>KVASS</p>")
			.xpect_contains("<span>10 slices</span>");
	}

	#[beet_core::test]
	async fn answers_a_seeds_record() {
		let (mut world, root) = settled(
			&format!(
				r#"<SeedFile path="recipe/borscht.json">{}</SeedFile>"#,
				badge("Badge.props", "$record")
			),
			None,
		)
		.await;
		html(&mut world, root)
			.xpect_contains("<p>BORSCHT</p>")
			.xpect_contains("<span>8 slices</span>");
	}

	#[beet_core::test]
	async fn coalesces_a_burst() {
		let (mut world, root) = settled(
			&badge("Badge.props", "{title:\"Borscht\", beets:0}"),
			None,
		)
		.await;
		let entity = declaration(&mut world);
		let calls = Arc::new(AtomicUsize::new(0));
		let counter = calls.clone();
		world.add_observer(
			move |ev: On<Insert<Loading>>, loading: Query<&Loading>| {
				if ev.entity == entity
					&& loading.get(ev.entity) == Ok(&Loading::InFlight)
				{
					counter.fetch_add(1, Ordering::SeqCst);
				}
			},
		);
		// each change asks for an answer before any lands
		for beets in 1..=5 {
			world.get_mut::<ScriptRecord>(entity).unwrap().input =
				value!({ "title": "Borscht", "beets": beets });
			ScriptCall::request::<ScriptRecord>(&mut world, entity);
		}
		TemplatePending::settle_owned(&mut world).await;
		html(&mut world, root).xpect_contains("<span>10 slices</span>");
		// the one in flight through the burst, and the newest
		calls.load(Ordering::SeqCst).xpect_eq(2);
	}

	#[beet_core::test]
	async fn a_throw_marks_the_record_and_keeps_its_answer() {
		let (mut world, root) = settled(
			&badge("Badge.props", "{title:\"Borscht\", beets:3}"),
			None,
		)
		.await;
		let entity = declaration(&mut world);
		world.get_mut::<ScriptRecord>(entity).unwrap().call =
			"Badge.broken".into();
		TemplatePending::settle_owned(&mut world).await;
		let failure = world.get::<RecordFailure>(entity).unwrap();
		failure.kind.xpect_eq(RecordFailureKind::Invalid);
		failure
			.message
			.to_string()
			.xpect_contains("`Badge.broken` refused")
			.xpect_contains("no beets to slice");
		world.get::<Loading>(entity).xpect_none();
		html(&mut world, root)
			.xpect_contains("<span>6 slices</span>")
			.xpect_contains("record-failed");
		// a call that answers again clears the mark
		world.get_mut::<ScriptRecord>(entity).unwrap().call =
			"Badge.props".into();
		TemplatePending::settle_owned(&mut world).await;
		world.get::<RecordFailure>(entity).xpect_none();
	}

	/// A world that never updates, only settled, waits for the first answer
	/// and syncs it to what reads it.
	#[beet_core::test]
	async fn a_settle_waits_for_the_first_answer() {
		let (mut world, root) = package(
			&badge("Badge.props", "{title:\"Borscht\", beets:1}"),
			None,
		)
		.await;
		world
			.run_async_local_then(async |world| {
				TemplatePending::settle_before(&world, Duration::from_secs(5))
					.await
			})
			.await
			.unwrap();
		html(&mut world, root).xpect_contains("<span>2 slices</span>");
	}
}
