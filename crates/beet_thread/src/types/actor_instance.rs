//! [`ActorInstance`]: an actor taking its turn from a document of its own.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The turn of an actor another document defines, on the [`Instance`] naming
/// it: that document's root is the actor, its action the turn.
///
/// An agent's document is its definition, ie the model answering, its
/// instructions and its tools, and running it in a thread is an instance of
/// it there, wherever an actor written in place would be:
///
/// ```bsx
/// <!-- actors/warrior.bsx -->
/// <Actor kind="Agent" {(DocMeta{title:"Fearless Warrior"}, ModelStreamer{provider:OpenAi})}>
/// 	<Router><Route path="make-choice" {AgentChoiceAction}/></Router>
/// </Actor>
/// <!-- in a thread -->
/// <Thread {Sequence}><Instance document="actors/warrior.bsx"/></Thread>
/// ```
///
/// Each instance is a tree of its own whose context is the thread it is in,
/// so one definition is at work in any number of threads at once and none
/// reads another. Naming the document any other way, ie as an author, runs
/// nothing.
///
/// An action spread on the instance speaks for the actor in place of its
/// document's, which is how a person's turn is waited on, ie
/// `<Instance document="actors/pete.md" {UserInput}/>`.
///
/// A definition changed during a turn is taken by the next
/// ([`HoldReload`]), an agent yet to read its tools' answers still being in
/// its turn.
///
/// Inserted as the document's actor lands ([`link_actor_instance`]), never
/// authored.
#[derive(Debug, Default, Clone, Component)]
#[require(Action<(), Outcome> = Action::new_async(ActorInstance::take_turn))]
pub struct ActorInstance {
	/// Who it is in the thread it is in, `None` until that is entered.
	pub(crate) actor: Option<ActorId>,
}

impl ActorInstance {
	/// Take the newest definition unless mid turn, then its turn, the
	/// definition kept until it ends.
	async fn take_turn(cx: ActionContext) -> Result<Outcome> {
		let site = cx.caller.clone();
		Self::closed(&site).await?;
		// what the last turn held back, where this one does not resume it
		if !Self::is_mid_turn(&site).await? {
			Self::release(&site).await?;
		}
		site.insert(HoldReload).await?;
		let actor = Self::actor(&site).await?;
		let outcome = site.world().entity(actor).call::<(), Outcome>(()).await;
		// an idle agent follows its document as any instance does
		if !Self::is_mid_turn(&site).await? {
			Self::release(&site).await?;
		}
		outcome
	}

	/// The actor the document at `site` defines, its root.
	async fn actor(site: &AsyncEntity) -> Result<Entity> {
		site.get(|activation: &Activation| activation.root)
			.await
			.map_err(|_| {
				bevyhow!("the actor's document has not been instantiated")
			})
	}

	/// Resolves once no turn is open at `site`, ie one whose call was dropped
	/// and is yet to be closed.
	async fn closed(site: &AsyncEntity) -> Result {
		while site
			.with_world(|world, entity| TurnGuard::any_open(world, entity))
			.await?
		{
			async_ext::yield_now().await;
		}
		Ok(())
	}

	/// Whether the actor has its tools' answers yet to read, so its next call
	/// is the same turn.
	async fn is_mid_turn(site: &AsyncEntity) -> Result<bool> {
		let actor = Self::actor(site).await?;
		site.world()
			.entity(actor)
			.with_state::<ThreadRecordsQuery, _>(
				|entity, query| -> Result<bool> {
					let actor = query.actor_id(entity)?;
					query.records(entity)?.owes_reading(&actor).xok()
				},
			)
			.await?
	}

	/// Take a definition held back, resolving once it is whole.
	async fn release(site: &AsyncEntity) -> Result {
		site.with(|mut site: EntityWorldMut| {
			site.remove::<HoldReload>();
		})
		.await?;
		TemplatePending::settle_root(site).await;
		Ok(())
	}
}

/// Observer: an actor landing as the root of an instanced document makes its
/// instance the actor's turn, or where the instance carries an action of its
/// own, the actor. As its document reloads in a thread already entered, it
/// takes the place of the one before it.
pub(crate) fn link_actor_instance(
	ev: On<Insert<(Actor, Participant)>>,
	mut commands: Commands,
) {
	let actor = ev.entity;
	commands.queue(move |world: &mut World| {
		// its action lands beside it
		EntityBuild::when_whole(world, actor, move |world| {
			let Some(site) = world
				.with_state::<(ActivationQuery, AncestorQuery<&Thread>), _>(
					|(documents, threads)| {
						documents
							.of_root(actor)
							.map(|(site, _)| site)
							.filter(|site| threads.get(*site).is_ok())
					},
				)
			else {
				return;
			};
			let instance = world.get::<ActorInstance>(site).cloned();
			let acts = |world: &World, entity| {
				world.get::<ActionMeta>(entity).is_some()
			};
			// who it is in a thread already entered
			let (speaker, entered) = if instance.is_none() && acts(world, site)
			{
				move_definition(world, actor, site);
				let entered =
					world.get::<ActorRef>(site).map(|actor| actor.0.clone());
				(site, entered)
			} else {
				if instance.is_none() && acts(world, actor) {
					world.entity_mut(site).insert(ActorInstance::default());
				}
				(actor, instance.and_then(|instance| instance.actor))
			};
			if let Some(entered) = entered {
				if let Err(err) =
					ThreadRecords::redefine_actor(world, speaker, entered)
				{
					world.handle_command_error::<ActorInstance>(err);
				}
			}
		});
	});
}

/// Move who the document's root `actor` is onto its instance `site`.
fn move_definition(world: &mut World, actor: Entity, site: Entity) {
	let mut actor = world.entity_mut(actor);
	let meta = actor.take::<DocMeta>();
	let participant = actor.take::<Participant>();
	let kind = actor.take::<Actor>();
	let mut site = world.entity_mut(site);
	if let Some(meta) = meta {
		site.insert(meta);
	}
	if let Some(participant) = participant {
		site.insert(participant);
	}
	if let Some(kind) = kind {
		site.insert(kind);
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	/// An entry of `documents` launched over a source store that emits each
	/// write, its threads entered.
	struct Launched {
		app: App,
		source: BlobStore,
	}

	impl Launched {
		async fn new(documents: &[(&str, &str)]) -> Self {
			let memory = InMemoryBlobStore::new();
			let source = BlobStore::new(memory.clone());
			for (path, text) in documents {
				source
					.insert(&FwdPath::new(*path).unwrap(), text.to_string())
					.await
					.unwrap();
			}
			let mut app = App::new();
			app.add_plugins(MinimalPlugins).install_types::<(
				ThreadPlugin,
				RecordPlugin,
				StorePlugin,
				SceneStorePlugin,
			)>();
			let world = app.world_mut();
			let compile = SourceCompile::new(
				PackageCompiler::new(
					DocParsers::of(world).clone(),
					PackageLoader::local_pds(&source),
				),
				source.clone(),
				fwd_path!("main.bsx"),
				BlobCache::new(BlobStore::temp()),
			);
			let root = world
				.spawn((compile.clone(), PackageFiles::new(source.clone())))
				.id();
			world
				.run_async_local_then(async move |world| {
					compile.link().await?.build_entry(&world, root).await
				})
				.await
				.unwrap();
			world.spawn(memory);
			let mut launched = Self { app, source };
			launched.settle().await;
			launched
		}

		async fn settle(&mut self) {
			AsyncRunner::settle_async_tasks(self.app.world_mut()).await;
			self.app.update();
		}

		/// Write `text` to the source document at `path`.
		async fn edit(&self, path: &str, text: &str) {
			self.source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}

		/// Run until `is_done`, a turn held open keeping the world from ever
		/// settling.
		async fn until(
			&mut self,
			what: &str,
			mut is_done: impl FnMut(&mut Self) -> bool,
		) {
			for _ in 0..2_000 {
				if is_done(self) {
					return;
				}
				AsyncRunner::step(&mut self.app).await;
			}
			panic!("never {what}");
		}

		/// Whether a turn is open in the thread named `name`.
		fn turn_open(&mut self, name: &str) -> bool {
			let thread = self.thread(name);
			let world = self.app.world_mut();
			let id = world.get::<Thread>(thread).unwrap().id();
			world
				.with_state::<ThreadWindows, _>(|windows| windows.turn_open(id))
		}

		/// The name of each actor of the thread named `name`.
		fn actors(&mut self, name: &str) -> Vec<String> {
			let thread = self.thread(name);
			self.app
				.world()
				.get::<ThreadRecords>(thread)
				.unwrap()
				.actors()
				.iter()
				.map(|actor| actor.name().to_string())
				.collect()
		}

		/// The thread named `name`.
		fn thread(&mut self, name: &str) -> Entity {
			self.app
				.world_mut()
				.query::<(Entity, &Thread)>()
				.iter(self.app.world())
				.find(|(_, thread)| thread.name() == name)
				.unwrap()
				.0
		}

		/// What each actor said in the thread named `name`, by its name.
		fn said(&mut self, name: &str) -> Vec<String> {
			let thread = self.thread(name);
			self.app
				.world()
				.get::<ThreadRecords>(thread)
				.unwrap()
				.content_posts()
				.map(|view| format!("{}: {}", view.actor.name(), view.post))
				.collect()
		}

		/// Run the behavior of the thread named `name` in a task.
		fn run(&mut self, name: &str) -> Store<Option<Outcome>> {
			let thread = self.thread(name);
			let outcome = Store::<Option<Outcome>>::default();
			let done = outcome.clone();
			self.app.world_mut().run_async_local(
				async move |world: AsyncWorld| -> Result {
					let ended =
						world.entity(thread).call::<(), Outcome>(()).await?;
					done.set(Some(ended));
					Ok(())
				},
			);
			outcome
		}

		/// The gate of the warrior in the thread named `name`.
		fn gate(&mut self, name: &str) -> MockGate {
			let thread = self.thread(name);
			let warrior = ActorId::from_name("Warrior").unwrap();
			let world = self.app.world_mut();
			world
				.entity_mut(thread)
				.iter_descendants()
				.into_iter()
				.filter(|child| {
					world
						.get::<ActorRef>(*child)
						.is_some_and(|actor| **actor == warrior)
				})
				.find_map(|child| world.get::<MockPostStreamer>(child))
				.unwrap()
				.gate()
				.clone()
		}
	}

	const WARRIOR: &str = r#"<Actor kind="Agent" {DocMeta{title:"Warrior"}} {MockPostStreamer{script:[Hold("I draw my sword")]}}/>"#;

	/// Two threads run one definition, a turn of each open at once, and
	/// neither agent reads a word of the other's thread.
	#[beet_core::test]
	async fn one_document_acts_in_two_threads() {
		let thread = |name: &str, text: &str| {
			format!(
				r#"<Thread name="{name}" {{Sequence}}>
	<Actor kind="Person" {{DocMeta{{title:"Ann"}}}}><PostText text="{text}"/></Actor>
	<Instance document="actors/echo.bsx"/>
	<Instance document="actors/warrior.bsx"/>
</Thread>"#
			)
		};
		let main =
			[thread("cave", "a beet falls"), thread("field", "it rains")]
				.concat();
		let mut launched = Launched::new(&[
			("main.bsx", &main),
			("actors/warrior.bsx", WARRIOR),
			(
				"actors/echo.bsx",
				r#"<Actor kind="Agent" {DocMeta{title:"Echo"}} {MockPostStreamer}/>"#,
			),
		])
		.await;
		let ended = [launched.run("cave"), launched.run("field")];
		launched
			.until("both mid word", |launched| {
				["cave", "field"].into_iter().all(|name| {
					launched.turn_open(name) && launched.said(name).len() == 3
				})
			})
			.await;
		for name in ["cave", "field"] {
			launched.gate(name).release();
		}
		launched.settle().await;
		ended
			.map(|ended| ended.get())
			.xpect_eq([Some(Outcome::PASS), Some(Outcome::PASS)]);
		for (name, text) in [("cave", "a beet falls"), ("field", "it rains")] {
			launched.said(name).xpect_eq(vec![
				format!("Ann: {text}"),
				format!("Echo: you said: {text}"),
				"Warrior: I draw my sword".to_string(),
			]);
		}
	}

	/// The turn under way ends on the definition it began with and the next is
	/// the new one's, its name too, where an idle instance of the same
	/// document takes the change at once.
	#[beet_core::test]
	async fn a_changed_definition_waits_for_the_next_turn() {
		let mut launched = Launched::new(&[
			(
				"main.bsx",
				r#"<Thread name="cave" {Sequence}><Instance document="actors/warrior.bsx"/></Thread>
<Thread name="field" {Sequence}><Instance document="actors/warrior.bsx"/></Thread>"#,
			),
			("actors/warrior.bsx", WARRIOR),
		])
		.await;
		let ended = launched.run("cave");
		launched
			.until("mid word", |launched| {
				launched.turn_open("cave") && launched.said("cave").len() == 1
			})
			.await;
		let gate = launched.gate("cave");
		launched
			.edit(
				"actors/warrior.bsx",
				r#"<Actor kind="Agent" {DocMeta{title:"Bard"}} {MockPostStreamer{script:[Text("I sing")]}}/>"#,
			)
			.await;
		launched
			.until("taken by the idle", |launched| {
				launched.actors("field") == ["Bard"]
			})
			.await;
		launched
			.actors("cave")
			.xpect_eq(vec!["Warrior".to_string()]);
		launched.turn_open("cave").xpect_true();
		gate.release();
		launched.settle().await;
		ended.get().xpect_eq(Some(Outcome::PASS));

		launched.run("cave");
		launched.settle().await;
		launched.said("cave").xpect_eq(vec![
			"Bard: I draw my sword".to_string(),
			"Bard: I sing".to_string(),
		]);
	}

	/// A definition that changes who the actor is to their thread, its role,
	/// is taken as a new name is.
	#[beet_core::test]
	async fn a_changed_role_is_taken() {
		let mut launched = Launched::new(&[
			(
				"main.bsx",
				r#"<Thread name="cave" {Sequence}><Instance document="actors/warrior.bsx"/></Thread>"#,
			),
			("actors/warrior.bsx", WARRIOR),
		])
		.await;
		launched
			.edit(
				"actors/warrior.bsx",
				r#"<Participant role="User" {DocMeta{title:"Warrior"}} {MockPostStreamer}/>"#,
			)
			.await;
		launched
			.until("a user", |launched| {
				let thread = launched.thread("cave");
				launched
					.app
					.world()
					.get::<ThreadRecords>(thread)
					.unwrap()
					.actors()[0]
					.kind() == ThreadActorKind::User
			})
			.await;
	}

	/// A tool called.
	#[action(exchange, pure)]
	#[derive(Component, Reflect)]
	#[reflect(Component)]
	fn ProbeTool(cx: ActionContext<String>) -> String { cx.input }

	/// An agent with its tools' answers yet to read is still in its turn, so
	/// it reads them as who asked.
	#[beet_core::test]
	async fn a_turn_lasts_until_its_tools_are_read() {
		let warrior = |text: &str| {
			format!(
				r#"<Actor kind="Agent" {{DocMeta{{title:"Warrior"}}}} {{MockPostStreamer{{script:[Call{{tool:"look", arguments:"up"}}, Text("{text}")]}}}}>
	<Router><Route path="look" {{ProbeTool}}/></Router>
</Actor>"#
			)
		};
		let mut launched = Launched::new(&[
			(
				"main.bsx",
				r#"<Thread name="cave" {Sequence}><Instance document="actors/warrior.bsx"/></Thread>"#,
			),
			("actors/warrior.bsx", &warrior("a beet")),
		])
		.await;
		for text in ["a carrot", "a turnip"] {
			launched.run("cave");
			launched.settle().await;
			launched.edit("actors/warrior.bsx", &warrior(text)).await;
			launched.settle().await;
		}
		for _ in 0..2 {
			launched.run("cave");
			launched.settle().await;
		}
		launched
			.said("cave")
			.into_iter()
			.filter(|said| said.starts_with("Warrior: a "))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"Warrior: a beet".to_string(),
				"Warrior: a turnip".to_string(),
			]);
	}

	/// An instance's own action speaks for the document's actor, and a
	/// document instanced twice is one actor taking two turns.
	#[beet_core::test]
	async fn an_instance_speaks_for_its_document() {
		let mut launched = Launched::new(&[
			(
				"main.bsx",
				r#"<Thread name="cave" {Sequence}>
	<Instance document="actors/echo.bsx"/>
	<Instance document="actors/ann.bsx" {UserInput}/>
	<Instance document="actors/echo.bsx"/>
</Thread>"#,
			),
			(
				"actors/echo.bsx",
				r#"<Actor kind="Agent" {DocMeta{title:"Echo"}} {MockPostStreamer}/>"#,
			),
			(
				"actors/ann.bsx",
				r#"<Actor kind="Person" {DocMeta{title:"Ann"}}/>"#,
			),
		])
		.await;
		let ended = launched.run("cave");
		launched.settle().await;
		ended.get().xpect_none();
		let thread = launched.thread("cave");
		let world = launched.app.world_mut();
		let id = world.get::<Thread>(thread).unwrap().id();
		let mut records = world.get_mut::<ThreadRecords>(thread).unwrap();
		records.actors().len().xpect_eq(2);
		records.post_text(id, None, "hello".into()).unwrap();
		launched.settle().await;
		ended.get().xpect_eq(Some(Outcome::PASS));
		launched
			.said("cave")
			.last()
			.unwrap()
			.xpect_eq("Echo: you said: hello");
	}

	/// A thread is entered once each document it instances has loaded, never
	/// without the actor one defines.
	#[beet_core::test]
	async fn a_thread_waits_for_its_actors_to_load() {
		let mut launched = Launched::new(&[
			("main.bsx", r#"<main/>"#),
			("actors/warrior.bsx", WARRIOR),
		])
		.await;
		let world = launched.app.world_mut();
		let root = world
			.query_filtered::<Entity, With<Activation>>()
			.single(world)
			.unwrap();
		let thread = world
			.spawn((ChildOf(root), Thread::new("late"), children![
				Instance::new(DocPath::parse("actors/warrior.bsx").unwrap())
			]))
			.id();
		app_ext::update_until(&mut launched.app, |world| {
			world.get::<ThreadRecords>(thread).is_some()
		})
		.await
		.xpect_true();
		launched
			.actors("late")
			.xpect_eq(vec!["Warrior".to_string()]);
	}

	/// Naming an agent's document runs nothing, nor does an instance of it
	/// outside a thread, which is that document and nobody's turn.
	#[beet_core::test]
	async fn an_agent_outside_a_thread_takes_no_turn() {
		let mut launched = Launched::new(&[
			(
				"main.bsx",
				r#"<main><Instance document="actors/warrior.bsx"/><Thread name="cave" {Sequence}><Participant role="System"><PostText text="by actors/warrior.bsx"/></Participant></Thread></main>"#,
			),
			("actors/warrior.bsx", WARRIOR),
		])
		.await;
		let world = launched.app.world_mut();
		world.query_once::<&ActorInstance>().len().xpect_eq(0);
		world.query_once::<&Actor>().len().xpect_eq(1);
		launched.actors("cave").xpect_eq(vec!["System".to_string()]);
	}

	/// A document declaring `[Post]` is a seed beneath the actor it is
	/// instanced under, its text its Markdown as written.
	#[beet_core::test]
	async fn a_document_seeds_a_thread() {
		let mut launched = Launched::new(&[
			(
				"main.bsx",
				r#"<Thread name="cave" {Sequence}>
	<Participant role="System">
		<PostText text="be brief"/>
		<Instance document="seeds/procedure.md"/>
		<PostText text="be kind"/>
	</Participant>
</Thread>"#,
			),
			(
				"seeds/procedure.md",
				"+++\n[Post]\n+++\n\nWe open at **nine**.\n\n- never late\n",
			),
		])
		.await;
		let thread = launched.thread("cave");
		let world = launched.app.world_mut();
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				Thread::enter(
					world,
					thread,
					ThreadEntry::parse(Request::get("cave").parts().clone())?,
				)
				.await
			})
			.await
			.unwrap();
		launched.said("cave").xpect_eq(vec![
			"System: be brief".to_string(),
			"System: We open at **nine**.\n\n- never late\n".to_string(),
			"System: be kind".to_string(),
		]);
	}
}
