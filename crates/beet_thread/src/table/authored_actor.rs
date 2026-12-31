use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "action")]
use beet_scene::prelude::*;
use bevy::ecs::system::SystemParam;

/// What an authored actor is written with, taken off its entity once the
/// thread's records hold it.
pub(crate) type AuthoredActor = (Actor, Participant, DocMeta);

/// Whoever a thread's scene writes and its records have yet to take, each
/// read as the [`ThreadActor`] it becomes: an [`Actor`], a [`Participant`] or
/// both.
///
/// ```bsx
/// <Thread {Sequence}>
/// 	<Participant role="System"><PostText text="be brief"/></Participant>
/// 	<Actor kind="Person" {(DocMeta{title:"Ann"}, UserInput)}/>
/// 	<Actor kind="Agent" {(DocMeta{title:"Coach"}, ModelStreamer{provider:OpenAi})}>
/// 		<Router><StoreToolset/></Router>
/// 	</Actor>
/// </Thread>
/// ```
///
/// - **Its role** is its [`Participant`]'s, else a person or a group is a user
///   and an agent an agent.
/// - **Its name** is its document's [`title`](DocMeta::title), else its
///   document's file name, else its role, ie `Agent`.
/// - **Its id** is its document's path for an instance of one
///   ([`ActorId::of_package`]), so it is the same actor in every thread and a
///   new title changes none, else its name in kebab-case, its thread's own.
///   An [`ActorRef`] beside it gives any other, ie two people of one name:
///   `<Actor kind="Person" {(DocMeta{title:"Ann"}, ActorRef("ann-2"))}/>`.
///
/// Posts beneath one are its seed, and an agent's tools are the routes of the
/// one `<Router>` beneath it, its own url space.
#[derive(SystemParam)]
pub struct AuthoredActorQuery<'w, 's> {
	actors: Query<
		'w,
		's,
		(
			Option<&'static Actor>,
			Option<&'static Participant>,
			Option<&'static ActorRef>,
			Option<&'static DocMeta>,
		),
		Or<(With<Actor>, With<Participant>)>,
	>,
	#[cfg(feature = "action")]
	documents: ActivationQuery<'w, 's>,
	/// The package a runtime runs, whose names every thread in it uses.
	#[cfg(feature = "action")]
	packages: AncestorQuery<'w, 's, &'static LinkedPackage>,
}

impl AuthoredActorQuery<'_, '_> {
	/// Whether `entity` is somebody the records have yet to take.
	pub fn contains(&self, entity: Entity) -> bool {
		self.actors.contains(entity)
	}

	/// The row the actor at `entity` becomes.
	///
	/// ## Errors
	///
	/// Errors where `entity` is nobody, or nothing they are called can be an
	/// id.
	pub fn read(&self, entity: Entity) -> Result<ThreadActor> {
		let (actor, participant, actor_ref, meta) = self.actors.get(entity)?;
		let role = match (participant, actor.map(|actor| actor.kind)) {
			(Some(participant), _) => participant.role,
			(None, Some(ActorKind::Agent)) => ActorRole::Agent,
			(None, _) => ActorRole::User,
		};
		let stem = self.file_stem(entity);
		let name = meta
			.and_then(|meta| meta.title.clone())
			.or_else(|| stem.clone())
			.unwrap_or_else(|| role.name().to_string());
		let id = match actor_ref {
			Some(actor_ref) => actor_ref.0.clone(),
			None => match self.document(entity) {
				Some(path) => ActorId::of_package(&path)?,
				None => ActorId::from_name(stem.as_ref().unwrap_or(&name))?,
			},
		};
		ThreadActor::new_with_id(id, name, role).xok()
	}

	/// The path of the document `entity` is an instance of, `None` for one
	/// written in place and one the package has no name for, ie a dependency's
	/// own dependency's.
	#[cfg(feature = "action")]
	fn document(&self, entity: Entity) -> Option<FwdPath> {
		let (site, activation) = self.documents.of(entity)?;
		self.packages
			.get(site)
			.ok()?
			.name_document(&activation.package, &activation.path)
	}
	#[cfg(not(feature = "action"))]
	fn document(&self, _entity: Entity) -> Option<FwdPath> { None }

	/// The file name of the document `entity` is an instance of, less its
	/// extension, `None` for one written in place.
	#[cfg(feature = "action")]
	fn file_stem(&self, entity: Entity) -> Option<String> {
		self.documents
			.of(entity)
			.and_then(|(_, activation)| activation.path.file_stem())
			.map(Into::into)
	}
	#[cfg(not(feature = "action"))]
	fn file_stem(&self, _entity: Entity) -> Option<String> { None }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::Action;
	use beet_action::prelude::ActionContext;
	use beet_action::prelude::ActionMeta;
	use beet_action::prelude::Outcome;
	use beet_core::prelude::*;
	use beet_net::prelude::PathPartial;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;

	/// Probe input for the markup-tool experiment.
	#[derive(Reflect, serde::Serialize, serde::Deserialize)]
	struct ProbeInput {
		/// a field
		value: String,
	}

	/// A routed tool, the shape of `tool_call`'s `AgentChoiceAction`.
	#[action(exchange, pure)]
	#[derive(Component, Reflect)]
	#[reflect(Component)]
	fn ProbeTool(cx: ActionContext<ProbeInput>) -> String { cx.value.clone() }

	/// A bespoke, non-actor loop step: a hand-written unit struct whose async `Action`
	/// is attached via `#[require]`, the shape a custom thread `Sequence` step takes.
	///
	/// Named for its short type path, which is what a BSX tag resolves by: a bare
	/// `Tick` collides with bevy's own `bevy::ecs::component::Tick` whenever a
	/// co-compiled crate registers it, and an ambiguous short path resolves to
	/// nothing rather than guessing.
	async fn tick_action(_cx: ActionContext) -> Result<Outcome> {
		Ok(Outcome::Pass(()))
	}
	#[derive(Component, Reflect, Default)]
	#[reflect(Component, Default)]
	#[require(Action<(), Outcome> = Action::new_async(tick_action))]
	struct TickStep;

	/// A thread must behave as an extensible `Sequence`: a bespoke action authored as a
	/// leading, non-actor child of the loop `Sequence` must survive reduce as a valid
	/// child (carry `ActionMeta`), so it runs alongside the actor turns.
	#[beet_core::test]
	fn bespoke_action_is_valid_sequence_child() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		app.register_type::<TickStep>();
		app.register_type::<ProbeTool>();
		let source = r#"
<Thread {Sequence}>
	<TickStep/>
	<Participant role="System"><PostText text="x"/></Participant>
	<Actor kind="Person" {DocMeta{title:"Camera"}} {TickStep}/>
	<Actor kind="Agent" {DocMeta{title:"Bot"}} {ModelStreamer{provider:Ollama}}>
		<Router><Route path="probe-tool" {ProbeTool}/></Router>
	</Actor>
</Thread>
"#;
		let root = BsxParser::spawn(app.world_mut(), source).unwrap();
		ThreadRecords::reduce_now(app.world_mut());
		// every remaining direct child of the Sequence must carry ActionMeta, else
		// `Sequence::valid_children` bails "sequence child has no action".
		let children: Vec<Entity> = app
			.world()
			.get::<Children>(root)
			.map(|children| children.iter().collect())
			.unwrap_or_default();
		for child in children {
			app.world().get::<ActionMeta>(child).xpect_some();
		}
	}

	/// Somebody written in a thread is read by a model as what they are, or
	/// as the role given them, named by their title and else by that, two of
	/// one name told apart by an [`ActorRef`].
	#[beet_core::test]
	fn an_actor_is_read_by_what_they_are() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let source = r#"
<Thread>
	<Participant role="System" {DocMeta{title:"Sys"}}/>
	<Actor kind="Agent" {DocMeta{title:"Bot"}}/>
	<Actor kind="Person"/>
	<Actor kind="Agent" {Participant{role:Developer}}/>
	<Actor kind="Person" {DocMeta{title:"Ann"}}/>
	<Actor kind="Person" {DocMeta{title:"Ann"}} {ActorRef("ann-2")}/>
</Thread>
"#;
		BsxParser::spawn(app.world_mut(), source).unwrap();
		ThreadRecords::reduce_now(app.world_mut());

		let thread = app
			.world_mut()
			.query_filtered::<Entity, With<Thread>>()
			.iter(app.world())
			.next()
			.unwrap();
		app.world()
			.get::<ThreadRecords>(thread)
			.unwrap()
			.actors()
			.iter()
			.map(|actor| {
				(
					actor.id().to_string(),
					actor.name().to_string(),
					actor.role(),
				)
			})
			.collect::<Vec<_>>()
			.xpect_eq(
				[
					("sys", "Sys", ActorRole::System),
					("bot", "Bot", ActorRole::Agent),
					("user", "User", ActorRole::User),
					("developer", "Developer", ActorRole::Developer),
					("ann", "Ann", ActorRole::User),
					("ann-2", "Ann", ActorRole::User),
				]
				.into_iter()
				.map(|(id, name, kind)| {
					(id.to_string(), name.to_string(), kind)
				})
				.collect::<Vec<_>>(),
			);
	}

	/// A route spreading an `#[action(exchange)]` in a runtime `.bsx` equips the
	/// same tool a `route::new` child would: reflect-inserting the component
	/// fires its `#[require]` chain (`Action`/`ExchangeOverload`) and
	/// the tool-definition pipeline derives the [`ToolDefinition`] the agent sends
	/// to the model. This is the contract the markup examples lean on.
	#[beet_core::test]
	fn bsx_tool_spread_fires_requires() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		app.register_type::<ProbeTool>();

		let source = r#"
<Thread>
	<Actor kind="Agent" {ModelStreamer{provider:Ollama}}>
		<Router><Route path="probe-tool" {ProbeTool}/></Router>
	</Actor>
</Thread>
"#;
		BsxParser::spawn(app.world_mut(), source).unwrap();
		app.world_mut().flush();

		// the tool entity gained its routed requires + the derived tool definition
		let tool = app
			.world_mut()
			.query_filtered::<Entity, With<ProbeTool>>()
			.single(app.world())
			.unwrap();
		app.world().get::<ExchangeOverload>(tool).xpect_some();
		app.world().get::<PathPartial>(tool).xpect_some();
		app.world().get::<ToolDefinition>(tool).xpect_some();
	}

	/// A long, multi-line seed prompt survives a `.bsx` `text=` attribute
	/// verbatim, using single quotes so embedded double quotes do not terminate
	/// it (the tool_call / coding_agent prompt shape).
	#[beet_core::test]
	fn bsx_seed_preserves_multiline_prompt() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let source = "
<Thread>
	<Participant role=\"System\">
		<PostText text='line one
respond: \"I open the door..\"
line three'/>
	</Participant>
</Thread>
";
		let thread = BsxParser::spawn(app.world_mut(), source).unwrap();
		ThreadRecords::reduce_now(app.world_mut());

		let records = app.world().get::<ThreadRecords>(thread).unwrap();
		records.posts()[0].to_string().xpect_eq(
			"line one\nrespond: \"I open the door..\"\nline three".to_string(),
		);
	}

	/// A `.bsx` author scene reduces into a `ThreadRecords` + behavior scene just
	/// like a Rust one: its actors, `<PostText>` seeds, a spread
	/// `{ModelStreamer}` behavior.
	#[beet_core::test]
	fn bsx_author_scene_reduces() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();

		let source = r#"
<Thread>
	<Participant role="System">
		<PostText text="be helpful"/>
	</Participant>
	<Actor kind="Agent" {ModelStreamer{provider:Ollama}}/>
</Thread>
"#;
		let thread = BsxParser::spawn(app.world_mut(), source).unwrap();
		ThreadRecords::reduce_now(app.world_mut());

		// the records hold both actors and the seed post
		let records = app.world().get::<ThreadRecords>(thread).unwrap();
		records.actors().len().xpect_eq(2);
		records.posts().len().xpect_eq(1);
		records.posts()[0]
			.to_string()
			.xpect_eq("be helpful".to_string());

		// the agent reduced to a single ActorRef carrying its streamer behavior;
		// the seed-only system actor was despawned
		app.world_mut()
			.query_filtered::<Entity, (With<ActorRef>, With<O11sStreamer>)>()
			.iter(app.world())
			.count()
			.xpect_eq(1);
		app.world_mut()
			.query_filtered::<Entity, Or<(With<Actor>, With<Participant>)>>()
			.iter(app.world())
			.count()
			.xpect_eq(0);
	}
}
