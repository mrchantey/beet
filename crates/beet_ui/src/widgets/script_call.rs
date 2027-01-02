//! [`ScriptCall`]: a drawing script called for an entity, coalesced, the one
//! call [`ScriptPicture`] and [`ScriptRecord`] each make.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::change_detection::ComponentTicks;
use bevy::ecs::change_detection::Tick;

/// A declaration calling a [`DrawingScript`] for its entity: what it names,
/// the `props` it hands the call, and what it does with the answer. Its
/// entity requires a [`ScriptCall`], which makes the call.
pub(super) trait ScriptCaller:
	'static + Send + Sync + Clone + Component
{
	/// The script, a file of the package.
	fn src(&self) -> &DocPath;
	/// The function the script answers with, ie `BeetLogo.parts`.
	fn call(&self) -> &SmolStr;
	/// The resources handed beside `props`, each by a short or full type
	/// path.
	fn resources(&self) -> &[ReflectName];
	/// The `props` the call is handed now, `None` while none has arrived,
	/// which calls nothing.
	fn props(&self, world: &mut World, entity: Entity)
	-> Result<Option<Value>>;
	/// Whether an input beyond the declaration and its resources changed
	/// between `last_run` and `this_run`, ie a picture's props.
	fn props_changed(
		_world: &mut World,
		_entity: Entity,
		_last_run: Tick,
		_this_run: Tick,
	) -> bool {
		false
	}
	/// A call has started.
	fn started(_world: &mut World, _entity: Entity) {}
	/// Land what a call answered, or why it failed.
	fn land(world: &mut World, entity: Entity, answer: Result<Value>);
}

/// The calls a [`ScriptCaller`] makes for its entity: the script read once
/// for its `src` and `call`, each resource read from the entity's scope, and
/// the calls coalesced, at most one in flight and one queued behind it, the
/// queued one the newest asked for. A call equal to the newest asked for,
/// the same script, function and input, calls nothing.
#[derive(Debug, Default, Component)]
pub(super) struct ScriptCall {
	/// The newest call asked for, answered, in flight or queued, `None` until
	/// the first is asked for.
	latest: Option<CallRequest>,
	/// One call in flight, and whether another was asked for meanwhile,
	/// called with [`latest`](Self::latest) once it lands.
	calling: CoalescingTrigger,
	/// The script last read.
	script: Option<ReadScript>,
}

/// One call as asked for: the script, the function it answers with and the
/// input handed it.
#[derive(Debug, Clone, PartialEq)]
struct CallRequest {
	src: DocPath,
	call: SmolStr,
	input: Value,
}

/// A drawing script as read for a declaration's `src` and `call`.
#[derive(Debug, Clone)]
struct ReadScript {
	src: DocPath,
	call: SmolStr,
	script: DrawingScript,
}

impl ReadScript {
	/// Whether this is the script `src` and `call` name.
	fn reads(&self, src: &DocPath, call: &SmolStr) -> bool {
		&self.src == src && &self.call == call
	}

	/// The script `src` names for `entity`, read through its package,
	/// answering by calling `call`.
	async fn read(
		entity: &AsyncEntity,
		src: DocPath,
		call: SmolStr,
	) -> Result<Self> {
		let path = src.clone();
		let source = entity
			.with_state::<PackageFilesQuery, Result<Blob>>(
				move |entity, packages| packages.read_as_held(entity, &path),
			)
			.await??
			.get()
			.await?;
		Self {
			script: DrawingScript::new(str::from_utf8(&source)?, call.clone()),
			src,
			call,
		}
		.xok()
	}
}

impl ScriptCall {
	/// Call again if `C`'s call changed since the newest asked for, queueing
	/// behind a call in flight. An input that does not read lands as the
	/// failure.
	pub(super) fn request<C: ScriptCaller>(world: &mut World, entity: Entity) {
		let request = match Self::call_request::<C>(world, entity) {
			Ok(Some(request)) => request,
			Ok(None) => return,
			Err(err) => return C::land(world, entity, Err(err)),
		};
		let Some(mut calls) = world.get_mut::<Self>(entity) else {
			return;
		};
		if calls.latest.as_ref() == Some(&request) {
			return;
		}
		calls.latest = Some(request.clone());
		if calls.calling.start() {
			Self::start::<C>(world, entity, request);
		}
	}

	/// The call `entity` makes now: its declaration's script and function,
	/// handed its props and each resource beside them, `None` while it has
	/// no props.
	fn call_request<C: ScriptCaller>(
		world: &mut World,
		entity: Entity,
	) -> Result<Option<CallRequest>> {
		let declaration = world
			.get::<C>(entity)
			.cloned()
			.ok_or_else(|| bevyhow!("the declaration on {entity:?} is gone"))?;
		let Some(props) = declaration.props(world, entity)? else {
			return Ok(None);
		};
		let resources = declaration
			.resources()
			.iter()
			.map(|name| {
				(name.clone(), Self::resource(world, entity, name)?).xok()
			})
			.collect::<Result<Vec<_>>>()?;
		CallRequest {
			src: declaration.src().clone(),
			call: declaration.call().clone(),
			// a call reads no variable of the page, so its colors are literal
			input: DrawingScript::input(
				props,
				DrawingFills::Literal,
				resources,
			)?,
		}
		.xsome()
		.xok()
	}

	/// The resource `name` names for `entity`, read from its scope, but for
	/// [`ThemeTones`], which are its user's ([`UserTonesQuery`]), so a call
	/// for a session's surface draws in the colors that session sees.
	fn resource(
		world: &mut World,
		entity: Entity,
		name: &ReflectName,
	) -> Result<Value> {
		if !Self::names_tones(world, name) {
			return name.read_scoped(world, entity);
		}
		let tones = world.with_state::<UserTonesQuery, _>(|user| {
			user.tones(entity).cloned()
		});
		let Some(tones) = tones else {
			return Value::Null.xok();
		};
		let registry = world.resource::<AppTypeRegistry>().read();
		reflect_value_ext::reflect_to_value(&tones, &registry)
			.ok_or_else(|| bevyhow!("`{name}` does not serialize"))
	}

	/// Whether `name` names [`ThemeTones`].
	fn names_tones(world: &World, name: &ReflectName) -> bool {
		name.carried_registration(&world.resource::<AppTypeRegistry>().read())
			.is_some_and(|registration| {
				registration.type_id() == core::any::TypeId::of::<ThemeTones>()
			})
	}

	/// Make `request` off a task of `entity`, landing the answer when done
	/// and starting the call queued behind it.
	fn start<C: ScriptCaller>(
		world: &mut World,
		entity: Entity,
		request: CallRequest,
	) {
		let script = world
			.get::<Self>(entity)
			.and_then(|calls| calls.script.clone())
			.filter(|script| script.reads(&request.src, &request.call));
		C::started(world, entity);
		world.entity_mut(entity).run_async_local(
			async move |entity: AsyncEntity| {
				let answered = Self::answer(&entity, request, script).await;
				let id = entity.id();
				entity
					.world()
					.with(move |world: &mut World| {
						let answer = answered.map(|(script, answer)| {
							if let Some(mut calls) = world.get_mut::<Self>(id) {
								calls.script = Some(script);
							}
							answer
						});
						C::land(world, id, answer);
						Self::next::<C>(world, id);
					})
					.await;
			},
		);
	}

	/// The script, read through the package unless already read, and what
	/// its call answers of the request's input.
	async fn answer(
		entity: &AsyncEntity,
		request: CallRequest,
		script: Option<ReadScript>,
	) -> Result<(ReadScript, Value)> {
		let script = match script {
			Some(script) => script,
			None => ReadScript::read(entity, request.src, request.call).await?,
		};
		let answer = script
			.script
			.answer(request.input, entity.world().clone())
			.await?;
		(script, answer).xok()
	}

	/// Start the call queued behind the one that landed, if any.
	fn next<C: ScriptCaller>(world: &mut World, entity: Entity) {
		let Some(calls) = world.get::<Self>(entity) else {
			return;
		};
		let queued = calls
			.calling
			.finish()
			.then(|| calls.latest.clone())
			.flatten();
		match queued {
			Some(request) => Self::start::<C>(world, entity, request),
			// asked for with nothing left to call: release it
			None => {
				calls.calling.finish();
			}
		}
	}

	/// Whether an input of `entity` changed between `last_run` and
	/// `this_run`: the declaration, its props or a resource it names.
	fn input_changed<C: ScriptCaller>(
		world: &mut World,
		entity: Entity,
		last_run: Tick,
		this_run: Tick,
	) -> bool {
		let changed = |ticks: Option<ComponentTicks>| {
			ticks.is_some_and(|ticks| ticks.is_changed(last_run, this_run))
		};
		if changed(world.entity(entity).get_change_ticks::<C>())
			|| C::props_changed(world, entity, last_run, this_run)
		{
			return true;
		}
		let resources = world
			.get::<C>(entity)
			.map(|declaration| declaration.resources().to_vec())
			.unwrap_or_default();
		resources
			.iter()
			.any(|name| changed(name.scoped_change_ticks(world, entity)))
			|| resources.iter().any(|name| Self::names_tones(world, name))
				&& UserTonesQuery::changed(world, entity, last_run, this_run)
	}

	/// Call again for each `C` an input of which changed since the last run,
	/// and for each still waiting on its first props.
	pub(super) fn recall<C: ScriptCaller>(
		world: &mut World,
		mut last_run: Local<Tick>,
	) {
		let this_run = world.change_tick();
		let last = core::mem::replace(&mut *last_run, this_run);
		let callers = world
			.query_filtered::<(Entity, &Self), With<C>>()
			.iter(world)
			.map(|(entity, calls)| (entity, calls.latest.is_none()))
			.collect::<Vec<_>>();
		for (entity, is_waiting) in callers {
			if is_waiting
				|| Self::input_changed::<C>(world, entity, last, this_run)
			{
				Self::request::<C>(world, entity);
			}
		}
	}
}
