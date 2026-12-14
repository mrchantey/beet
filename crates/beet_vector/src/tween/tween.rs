//! [`Tween`] and [`Spin`], actions changing one value over time.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::reflect_value_ext;
use bevy::reflect::TypeRegistry;
use core::time::Duration;

/// An action changing one value of its entity over time, from the value
/// there to `to`, completing with [`Outcome::PASS`] when its clock reaches
/// the change's end, so it composes with every other action.
///
/// Its entity is the one [`ActionOf`] relates it, or a group above it, to,
/// else its tree's agent ([`AgentQuery`]). Its value is `field`, ie
/// `Transform.scale` or `@fill`, and `to` and `from` are read as that
/// value's type through the spellings every seam takes, so `"#006C4F"` is a
/// color. As it starts it adds one change to the [`TimelinePlayer`] beside
/// its clock, so a tween of 600ms is one change, never one per frame. With
/// no `duration` it is a set, passing at the instant it starts.
///
/// ```bsx
/// <Tween field="Transform.scale" to={[1, 1, 1]} duration="600ms"
/// 	ease=EaseFunction::BackOut {ActionOf($entity:bottom)}/>
/// ```
///
/// Of two changing one value, the newest begun wins and holds its end, the
/// older still completing at its own end, changing nothing. One interrupted,
/// by a [`Race`], a failing [`Parallel`] or an [`InterruptRun`], freezes the
/// value where it was.
///
/// ## Errors
/// Fails its call, naming the tween, where its field names a type or field
/// that does not exist, `to` or `from` cannot be read as its type, nothing
/// lies between them, or an absent attribute has no `from`.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(ContinueRun)]
pub struct Tween {
	/// The value changed.
	#[reflect(@RequiredField)]
	pub field: TweenField,
	/// The value it changes to.
	#[reflect(@RequiredField)]
	pub to: Value,
	/// The value it changes from, the value there now where `None`.
	pub from: Option<Value>,
	/// How long the change takes, one second by default, none for a set.
	pub duration: Duration,
	/// The shape of the change, [`EaseFunction::CubicInOut`] by default.
	pub ease: EaseFunction,
}

/// An action turning its entity about Z by `degrees`, clockwise when
/// positive, a turn that may pass a full one, which a [`Tween`] of a
/// rotation cannot. It changes `Transform.rotation` as an angle, and is
/// otherwise a [`Tween`].
///
/// ```bsx
/// <Spin degrees=360 duration="1200ms" {ActionOf($entity:logo)}/>
/// ```
///
/// ## Errors
/// Fails its call where the entity has no [`Transform`], or its rotation is
/// not about Z.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(ContinueRun)]
pub struct Spin {
	/// How far it turns, in degrees, clockwise when positive.
	#[reflect(@RequiredField)]
	pub degrees: f32,
	/// The angle about Z it turns from, the angle now where `None`.
	pub from: Option<f32>,
	/// How long the turn takes, one second by default.
	pub duration: Duration,
	/// The shape of the turn, [`EaseFunction::CubicInOut`] by default.
	pub ease: EaseFunction,
}

/// The change a running [`Tween`] or [`Spin`] made, which an interruption
/// freezes.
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
	segment: Segment<TimelineValue>,
}

/// What a tween asks of its value as it starts.
struct TweenChange {
	field: TweenField,
	/// Both ends, read once the value there now is known.
	ends: TweenEnds,
	duration: Duration,
	ease: EaseFunction,
}

/// The ends of a [`TweenChange`].
enum TweenEnds {
	/// A [`Tween`]'s, authored values.
	Values { from: Option<Value>, to: Value },
	/// A [`Spin`]'s, angles about Z.
	Turn { from: Option<f32>, degrees: f32 },
}

impl Default for Tween {
	fn default() -> Self {
		Self {
			field: default(),
			to: default(),
			from: None,
			duration: Duration::from_secs(1),
			ease: EaseFunction::CubicInOut,
		}
	}
}

impl Default for Spin {
	fn default() -> Self {
		Self {
			degrees: 0.,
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
			to: to.into(),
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

	/// Registers both tweens, their starts and their interruptions.
	pub(crate) fn register(app: &mut App) {
		app.register_type::<Self>()
			.register_type::<Spin>()
			.add_observer(Self::on_start)
			.add_observer(Self::on_interrupt);
	}

	/// As a run of a [`Tween`] or [`Spin`] starts, adds its change.
	fn on_start(
		ev: On<StartRunning<()>>,
		mut commands: Commands,
		tweens: Query<&Tween>,
		spins: Query<&Spin>,
	) {
		let action = ev.event().entity;
		let change = match (tweens.get(action), spins.get(action)) {
			(Ok(tween), _) => TweenChange {
				field: tween.field.clone(),
				ends: TweenEnds::Values {
					from: tween.from.clone(),
					to: tween.to.clone(),
				},
				duration: tween.duration,
				ease: tween.ease,
			},
			(_, Ok(spin)) => TweenChange {
				field: TweenField::parse("Transform.rotation")
					.expect("a valid field"),
				ends: TweenEnds::Turn {
					from: spin.from,
					degrees: spin.degrees,
				},
				duration: spin.duration,
				ease: spin.ease,
			},
			_ => return,
		};
		commands.queue(move |world: &mut World| {
			if let Err(err) = change.start(world, action)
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
	fn end(mut entity: EntityWorldMut) -> Result {
		entity.remove::<TweenRun>();
		EndRun(Outcome::PASS).apply(entity)
	}
}

impl Spin {
	/// Turns by `degrees`, clockwise when positive, over one second.
	pub fn new(degrees: f32) -> Self {
		Self {
			degrees,
			..default()
		}
	}

	/// This turn over `duration`.
	pub fn lasting(mut self, duration: Duration) -> Self {
		self.duration = duration;
		self
	}

	/// This turn shaped by `ease`.
	pub fn eased(mut self, ease: EaseFunction) -> Self {
		self.ease = ease;
		self
	}

	/// The angle about Z of `rotation`, in degrees.
	///
	/// # Errors
	/// Errors where it is a rotation about another axis.
	fn angle_about_z(rotation: Quat) -> Result<f32> {
		const EPSILON: f32 = 1e-5;
		if rotation.x.abs() > EPSILON || rotation.y.abs() > EPSILON {
			bevybail!(
				"is turned about another axis than Z, so it cannot spin: \
				 {rotation}"
			);
		}
		(2. * rotation.z.atan2(rotation.w)).to_degrees().xok()
	}
}

impl TweenChange {
	/// Adds the change of `action`, run on its agent at its clock's time, and
	/// says when it ends.
	fn start(self, world: &mut World, action: Entity) -> Result {
		let field = self.field.clone();
		let (agent, clock, now) = world
			.with_state::<(AgentQuery, ClockQuery), _>(
				|(agents, clocks)| -> Result<(Entity, Entity, Duration)> {
					(
						agents.entity(action),
						clocks.clock(action)?,
						clocks.now(action)?,
					)
						.xok()
				},
			)?;
		let named = |err: BevyError| {
			bevyhow!("the tween at {action} of `{field}` on {agent} {err}")
		};
		let address = LiveAddress {
			entity: agent,
			field: field.clone(),
		};
		let base = field.target(world, agent).read(world).map_err(named)?;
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
			RunWake::new(now + self.duration, Tween::end),
		));
		Ok(())
	}

	/// Both ends of the change of `address`, from the value in effect now:
	/// the change on its clock's player holding it, else `base`, the value
	/// in the world.
	fn ends(
		&self,
		world: &World,
		clock: Entity,
		address: &LiveAddress,
		base: &Option<TimelineValue>,
	) -> Result<(TimelineValue, TimelineValue)> {
		let registry = world.resource::<AppTypeRegistry>().read();
		let def_ids = world.resource::<DefIds>();
		let target = address.target(&registry, def_ids)?;
		let held = TimelinePlayer::sample(world, clock, address);
		match &self.ends {
			TweenEnds::Values { from, to } => {
				let from = match from {
					Some(from) => Self::stored(from, target, &registry)?,
					None => match held {
						Some(held) => held.to_timeline_value(&registry)?,
						None => base.clone(),
					}
					.ok_or_else(|| {
						bevyhow!("is absent, so a tween of it needs a `from`")
					})?,
				};
				(from, Self::stored(to, target, &registry)?).xok()
			}
			TweenEnds::Turn { from, degrees } => {
				let from = match from {
					Some(from) => *from,
					None => {
						let rotation = match held {
							Some(held) => held.field::<Quat>(),
							None => world
								.get::<Transform>(address.entity)
								.map(|transform| transform.rotation),
						}
						.ok_or_else(|| {
							bevyhow!("has no `Transform` to spin")
						})?;
						Spin::angle_about_z(rotation)?
					}
				};
				(
					TimelineValue::Angle(from),
					TimelineValue::Angle(from + degrees),
				)
					.xok()
			}
		}
	}

	/// `value` in its type's own serde form, as a stored timeline holds it:
	/// an attribute's as markup holds it, a field's read through its type's
	/// spellings, so `"#006C4F"` is the color's serde form.
	fn stored(
		value: &Value,
		target: TimelineTarget,
		registry: &TypeRegistry,
	) -> Result<TimelineValue> {
		let TimelineTarget::Field(type_id) = target else {
			return TimelineValue::Value(value.clone()).xok();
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
			.xmap(TimelineValue::Value)
			.xok()
	}
}

impl TweenRun {
	/// Freezes the value where the change had reached, by a set at the
	/// clock's time, unless the change is over or a newer one holds the
	/// value.
	fn freeze(&self, world: &mut World) -> Result {
		let Some(now) = world.get::<RunClock>(self.clock).map(RunClock::now)
		else {
			return Ok(());
		};
		if now >= self.segment.end()
			|| TimelinePlayer::active_start(world, self.clock, &self.address)
				!= Some(self.segment.start)
		{
			return Ok(());
		}
		let reached = match (&self.segment.from, &self.segment.to) {
			(TimelineValue::Angle(from), TimelineValue::Angle(to)) => {
				let eased =
					*self.segment.progress(now).eased(self.segment.ease);
				Some(TimelineValue::Angle(from + (to - from) * eased))
			}
			_ => {
				let registry = world.resource::<AppTypeRegistry>().clone();
				TimelinePlayer::sample(world, self.clock, &self.address)
					.map(|held| held.to_timeline_value(&registry.read()))
					.transpose()?
					.flatten()
			}
		};
		let Some(reached) = reached else {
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

impl SampledValue {
	/// This value as a timeline holds one, `None` for an attribute not
	/// there.
	///
	/// # Errors
	/// Errors where a field's value has no serde form.
	pub fn to_timeline_value(
		&self,
		registry: &TypeRegistry,
	) -> Result<Option<TimelineValue>> {
		match self {
			Self::Absent => None,
			Self::Attribute(value) => Some(TimelineValue::Value(value.clone())),
			Self::Field(value) => Some(TimelineValue::Value(
				// deref the `Arc`, itself reflected, to the value it holds
				reflect_value_ext::reflect_to_value(
					value.as_ref().as_partial_reflect(),
					registry,
				)
				.ok_or_else(|| bevyhow!("holds a value with no serde form"))?,
			)),
		}
		.xok()
	}
}
