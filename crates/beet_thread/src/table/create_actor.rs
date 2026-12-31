use crate::prelude::*;
use beet_core::prelude::*;

/// Author a [`ThreadActor`] in markup, ie `<CreateActor name="Agent" kind="Agent"/>`.
///
/// Its id is its name in kebab-case ([`ActorId::from_name`]): set `id` where
/// the name gives none, or two actors share a name, ie
/// `<CreateActor name="Ann" id="ann-2"/>`. The id is what its posts, its
/// joins and an entry's [`ActorRef`] name it by, so it stays when the name
/// changes.
///
/// Spread behavior and nest seeds as children, and an agent's tools as the
/// routes of the one `<Router>` beneath it, its own url space, ie
/// `<CreateActor name="Agent" kind="Agent" {ModelStreamer{provider:OpenAi}}>
///   <CreatePost text="hello"/>
///   <Router><StoreToolset/></Router>
/// </CreateActor>`.
#[template]
pub fn CreateActor(
	#[prop] name: String,
	kind: ThreadActorKind,
	id: Option<ActorId>,
) -> Result<impl Bundle> {
	let actor = match id {
		Some(id) => ThreadActor::new_with_id(id, name, kind),
		None => ThreadActor::new(name, kind)?,
	};
	// forward seed posts / tools as children of the actor entity via `<slot/>`
	rsx! { <span {actor}><slot/></span> }.xok()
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
	<CreateActor name="System" kind="System"><CreatePost text="x"/></CreateActor>
	<CreateActor name="Camera" kind="User" {TickStep}/>
	<CreateActor name="Bot" kind="Agent" {ModelStreamer{provider:Ollama}}>
		<Router><Route path="probe-tool" {ProbeTool}/></Router>
	</CreateActor>
</div>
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

	/// A `kind="..."` attribute resolves to the named [`ThreadActorKind`] variant rather
	/// than silently defaulting to `Agent`: a string attribute coercing to a unit
	/// enum variant by name (`kind="User"` -> `ThreadActorKind::User`).
	#[beet_core::test]
	fn kind_attribute_resolves_to_variant() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let source = r#"
<Thread>
	<CreateActor name="Sys" kind="System"/>
	<CreateActor name="Bot" kind="Agent"/>
	<CreateActor name="Person" kind="User"/>
</div>
"#;
		BsxParser::spawn(app.world_mut(), source).unwrap();
		ThreadRecords::reduce_now(app.world_mut());

		let thread = app
			.world_mut()
			.query_filtered::<Entity, With<Thread>>()
			.iter(app.world())
			.next()
			.unwrap();
		let kinds = app
			.world()
			.get::<ThreadRecords>(thread)
			.unwrap()
			.actors()
			.iter()
			.map(|actor| actor.kind())
			.collect::<Vec<_>>();
		kinds.contains(&ThreadActorKind::System).xpect_true();
		kinds.contains(&ThreadActorKind::User).xpect_true();
		kinds.contains(&ThreadActorKind::Agent).xpect_true();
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
	<CreateActor name="Agent" kind="Agent" {ModelStreamer{provider:Ollama}}>
		<Router><Route path="probe-tool" {ProbeTool}/></Router>
	</CreateActor>
</div>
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
	<CreateActor name=\"System\" kind=\"System\">
		<CreatePost text='line one
respond: \"I open the door..\"
line three'/>
	</CreateActor>
</div>
";
		let thread = BsxParser::spawn(app.world_mut(), source).unwrap();
		ThreadRecords::reduce_now(app.world_mut());

		let records = app.world().get::<ThreadRecords>(thread).unwrap();
		records.posts()[0].to_string().xpect_eq(
			"line one\nrespond: \"I open the door..\"\nline three".to_string(),
		);
	}

	/// A `.bsx` author scene reduces into a `ThreadRecords` + behavior scene just
	/// like a Rust one: `<CreateActor>` actors, `<CreatePost>` seeds, a spread
	/// `{ModelStreamer}` behavior.
	#[beet_core::test]
	fn bsx_author_scene_reduces() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();

		// the root carries `Thread` via a spread on a lowercase element (which
		// nests children natively); actors are `<CreateActor>` tags that forward
		// their seed/tool children through a `<slot/>`.
		let source = r#"
<Thread>
	<CreateActor name="System" kind="System">
		<CreatePost text="be helpful"/>
	</CreateActor>
	<CreateActor name="Agent" kind="Agent" {ModelStreamer{provider:Ollama}}/>
</div>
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
			.query::<&ThreadActor>()
			.iter(app.world())
			.count()
			.xpect_eq(0);
	}
}
