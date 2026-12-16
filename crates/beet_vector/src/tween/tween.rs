//! [`Tween`], an action changing one value over time.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::reflect_value_ext;
use bevy::reflect::TypeRegistry;
use core::time::Duration;

/// An action changing one value of its entity over time, from the value
/// there to `to`, or by `by`, completing with [`Outcome::PASS`] when its
/// clock reaches the change's end, so it composes with every other action.
///
/// Its entity is the one it acts on ([`ActionOfQuery`]), the nearest
/// [`ActionOf`]'s target at or above it, else its tree's root. Its value is
/// `field`, ie
/// `Transform.scale`, a field view's part, ie `Transform.rotation:z`, or `@fill`,
/// and `to`, `by` and `from` are read as that value's type through the
/// spellings every seam takes, so `"#006C4F"` is a color. As it starts it
/// adds one change to the [`TimelinePlayer`] beside its clock, so a tween of
/// 600ms is one change, never one per frame. With no `duration` it is a
/// set, passing at the instant it starts.
///
/// ```bsx
/// <Tween field="Transform.scale" to={[1, 1, 1]} duration="600ms"
/// 	ease=EaseFunction::BackOut {ActionOf($entity:bottom)}/>
/// <!-- a spin, clockwise since y points down, passing a full turn -->
/// <Tween field="Transform.rotation:z" by=360 duration="1200ms"
/// 	{ActionOf($entity:logo)}/>
/// ```
///
/// `by` is a relative end, added to the value there as it starts in that
/// value's stored form: a number to a number, a list to a list as long.
///
/// Of two changing one value, the newest begun wins and holds its end, the
/// older still completing at its own end, changing nothing. Two changing
/// different parts of one value through its field view compose. One interrupted,
/// by a [`Race`], a failing [`Parallel`] or an [`InterruptRun`], freezes the
/// value where it was.
///
/// ## Errors
/// Fails its call, naming the tween, where it holds both or neither of `to`
/// and `by`, its field names a type, field or view part that does not exist
/// or a field within a value stored whole, ie `Transform.scale.x`, its ends
/// cannot be read as its type, `by` cannot be added, nothing lies between
/// them, or an absent attribute has no `from`.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(ContinueRun)]
pub struct Tween {
	/// The value changed.
	#[reflect(@RequiredField)]
	pub field: TweenField,
	/// The value it changes to, where it has no `by`.
	pub to: Option<Value>,
	/// How far it changes from the value there, where it has no `to`.
	pub by: Option<Value>,
	/// The value it changes from, the value there now where `None`.
	pub from: Option<Value>,
	/// How long the change takes, one second by default, none for a set.
	pub duration: Duration,
	/// The shape of the change, [`EaseFunction::CubicInOut`] by default.
	pub ease: EaseFunction,
}

/// The change a running [`Tween`] made, which an interruption freezes.
#[derive(Debug, Clone, Component)]
#[component(storage = "SparseSet", clone_behavior = Ignore)]
struct TweenRun {
	/// The tween.
	action: Entity,
	/// The clock it keeps, beside its player.
	clock: Entity,
	/// The value it changes.
	address: LiveAddress,
	/// The change.
	segment: Segment<Value>,
}

/// Where a [`Tween`] ends.
#[derive(Debug, Clone)]
enum TweenEnd {
	/// At this value.
	To(Value),
	/// This far from where it starts.
	By(Value),
}

impl Default for Tween {
	fn default() -> Self {
		Self {
			field: default(),
			to: None,
			by: None,
			from: None,
			duration: Duration::from_secs(1),
			ease: EaseFunction::CubicInOut,
		}
	}
}

impl Tween {
	/// Changes `field` to `to`, over one second.
	///
	/// # Errors
	/// Errors where `field` is no tween field ([`TweenField::parse`]).
	pub fn new(field: &str, to: impl Into<Value>) -> Result<Self> {
		Self {
			field: TweenField::parse(field)?,
			to: Some(to.into()),
			..default()
		}
		.xok()
	}

	/// Changes `field` by `by` from the value there, over one second.
	///
	/// # Errors
	/// Errors where `field` is no tween field ([`TweenField::parse`]).
	pub fn by(field: &str, by: impl Into<Value>) -> Result<Self> {
		Self {
			field: TweenField::parse(field)?,
			by: Some(by.into()),
			..default()
		}
		.xok()
	}

	/// This tween from `from`.
	pub fn from(mut self, from: impl Into<Value>) -> Self {
		self.from = Some(from.into());
		self
	}

	/// This tween over `duration`.
	pub fn lasting(mut self, duration: Duration) -> Self {
		self.duration = duration;
		self
	}

	/// This tween shaped by `ease`.
	pub fn eased(mut self, ease: EaseFunction) -> Self {
		self.ease = ease;
		self
	}

	/// Registers tweens, their starts and their interruptions.
	pub(crate) fn register(app: &mut App) {
		app.register_type::<Self>()
			.add_observer(Self::on_start)
			.add_observer(Self::on_interrupt);
	}

	/// Where this tween ends.
	///
	/// # Errors
	/// Errors where it holds both or neither of `to` and `by`.
	fn end(&self) -> Result<TweenEnd> {
		match (&self.to, &self.by) {
			(Some(to), None) => TweenEnd::To(to.clone()).xok(),
			(None, Some(by)) => TweenEnd::By(by.clone()).xok(),
			(Some(_), Some(_)) => {
				bevybail!("holds both `to` and `by`, where it takes one")
			}
			(None, None) => {
				bevybail!("holds neither `to` nor `by`, where it takes one")
			}
		}
	}

	/// As a run of a [`Tween`] starts, adds its change.
	fn on_start(
		ev: On<StartRunning<()>>,
		mut commands: Commands,
		tweens: Query<&Tween>,
	) {
		let action = ev.event().entity;
		let Ok(tween) = tweens.get(action) else {
			return;
		};
		let tween = tween.clone();
		commands.queue(move |world: &mut World| {
			if let Err(err) = tween.start(world, action)
				&& let Ok(entity) = world.get_entity_mut(action)
				&& let Err(err) = FailRun::<Outcome>::new(err).apply(entity)
			{
				world.handle_command_error::<Tween>(err);
			}
		});
	}

	/// As a running tween's run is removed before its end, freezes its value
	/// where it was.
	fn on_interrupt(
		ev: On<Remove<Running<Outcome>>>,
		mut commands: Commands,
		runs: Query<&TweenRun>,
	) {
		let Ok(run) = runs.get(ev.event().event_target()) else {
			return;
		};
		let run = run.clone();
		commands.queue(move |world: &mut World| {
			if let Err(err) = run.freeze(world) {
				world.handle_command_error::<Tween>(err);
			}
		});
	}

	/// Ends the run, its change over.
	fn finish(mut entity: EntityWorldMut) -> Result {
		entity.remove::<TweenRun>();
		EndRun(Outcome::PASS).apply(entity)
	}

	/// Adds the change of `action`, run on the entity it acts on at its
	/// clock's time, and
	/// says when it ends.
	fn start(self, world: &mut World, action: Entity) -> Result {
		let field = self.field.clone();
		let (target, clock, now) = world
			.with_state::<(ActionOfQuery, ClockQuery), _>(
				|(targets, clocks)| -> Result<(Entity, Entity, Duration)> {
					(
						targets.entity(action),
						clocks.clock(action)?,
						clocks.now(action)?,
					)
						.xok()
				},
			)?;
		let named = |err: BevyError| {
			bevyhow!("the tween at {action} of `{field}` on {target} {err}")
		};
		let address = LiveAddress {
			entity: target,
			field: field.clone(),
		};
		// the whole value there, a view part's field included
		let base = field.target(world, target).read(world).map_err(named)?;
		let (from, to) =
			self.ends(world, clock, &address, &base).map_err(named)?;
		let segment = Segment {
			start: now,
			duration: self.duration,
			from,
			to,
			ease: self.ease,
		};
		TimelinePlayer::push(
			world,
			clock,
			action,
			address.clone(),
			base,
			segment.clone(),
		)
		.map_err(named)?;
		world.entity_mut(action).insert((
			TweenRun {
				action,
				clock,
				address,
				segment,
			},
			RunWake::new(now + self.duration, Tween::finish),
		));
		Ok(())
	}

	/// Both ends of the change of `address`, from the value in effect now:
	/// the change on its clock's player holding it, else `base`, the whole
	/// value in the world, a part read from it through its field view.
	fn ends(
		&self,
		world: &World,
		clock: Entity,
		address: &LiveAddress,
		base: &Option<Value>,
	) -> Result<(Value, Value)> {
		let end = self.end()?;
		let types = SampleTypes::of(world);
		// the value in effect, read before the registry is held below
		let held =
			match (&self.from, TimelinePlayer::sample(world, clock, address)) {
				(Some(_), _) => None,
				(None, Some(held)) => held.to_value(&types.registry())?,
				(None, None) => Self::now(address, base, &types)?,
			};
		let registry = types.registry();
		let target = address.target(&registry, types.def_ids())?;
		let from = match &self.from {
			Some(from) => Self::stored(from, target, &registry)?,
			None => held.ok_or_else(|| {
				bevyhow!("is absent, so a tween of it needs a `from`")
			})?,
		};
		let to = match end {
			TweenEnd::To(to) => Self::stored(&to, target, &registry)?,
			TweenEnd::By(by) => {
				let by = Self::stored(&by, target, &registry)?;
				Self::add(&from, &by).ok_or_else(|| {
					bevyhow!(
						"cannot be changed by `{by}` from `{from}`, a number \
						 adding to a number and a list to a list as long"
					)
				})?
			}
		};
		(from, to).xok()
	}

	/// The value of `address` in `base`, the whole value there, a part read
	/// through its field view.
	fn now(
		address: &LiveAddress,
		base: &Option<Value>,
		types: &SampleTypes,
	) -> Result<Option<Value>> {
		if address.view_part().is_none() {
			return base.clone().xok();
		}
		let mut tracks = TrackMap::default();
		tracks.insert_base(address.clone(), base.as_ref(), types)?;
		tracks
			.sample_address(address, Duration::ZERO)
			.map(|part| part.to_value(&types.registry()))
			.transpose()?
			.flatten()
			.xok()
	}

	/// `from` and `by` added in their stored form, a number to a number and
	/// a list to a list as long, `None` for anything else.
	fn add(from: &Value, by: &Value) -> Option<Value> {
		let number = |value: &Value| match value {
			Value::Int(value) => Some(*value as f64),
			Value::Uint(value) => Some(*value as f64),
			Value::Float(value) => Some(*value),
			_ => None,
		};
		match (from, by) {
			(Value::List(from), Value::List(by)) if from.len() == by.len() => {
				from.iter()
					.zip(by)
					.map(|(from, by)| Self::add(from, by))
					.collect::<Option<Vec<_>>>()
					.map(Value::List)
			}
			(from, by) => Some(Value::Float(number(from)? + number(by)?)),
		}
	}

	/// `value` in its type's stored form, as a stored timeline holds it: an
	/// attribute's as markup holds it, a field's or a part's read through its
	/// type's spellings, so `"#006C4F"` is the color's stored form.
	fn stored(
		value: &Value,
		target: TimelineTarget,
		registry: &TypeRegistry,
	) -> Result<Value> {
		let TimelineTarget::Field(type_id) = target else {
			return value.clone().xok();
		};
		let Some(reflected) = reflect_value_ext::value_to_reflect(
			value,
			Some(type_id),
			registry,
		)?
		else {
			let name = registry
				.get_type_info(type_id)
				.map(|info| info.type_path_table().short_path())
				.unwrap_or("an unregistered type");
			bevybail!("is `{name}`, which cannot be read from `{value}`");
		};
		reflect_value_ext::reflect_to_value(reflected.as_ref(), registry)
			.unwrap_or_else(|| value.clone())
			.xok()
	}
}

impl TweenRun {
	/// Freezes the value where the change had reached, by a set at the
	/// clock's time, unless the change is over, a newer one holds the value
	/// or its entity is gone, ie removed by a [`RemoveEntity`].
	fn freeze(&self, world: &mut World) -> Result {
		let Some(now) = world.get::<RunClock>(self.clock).map(RunClock::now)
		else {
			return Ok(());
		};
		if world.get_entity(self.address.entity).is_err() {
			return Ok(());
		}
		if now >= self.segment.end()
			|| TimelinePlayer::active_start(world, self.clock, &self.address)
				!= Some(self.segment.start)
		{
			return Ok(());
		}
		let registry = world.resource::<AppTypeRegistry>().clone();
		let Some(reached) =
			TimelinePlayer::sample(world, self.clock, &self.address)
				.map(|held| held.to_value(&registry.read()))
				.transpose()?
				.flatten()
		else {
			return Ok(());
		};
		TimelinePlayer::push(
			world,
			self.clock,
			self.action,
			self.address.clone(),
			None,
			Segment::new(reached.clone(), reached)
				.starting(now)
				.lasting(Duration::ZERO),
		)
	}
}
