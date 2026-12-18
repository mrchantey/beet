//! [`Subtitles`], the cues of whatever runs shown as text in the picture.
use crate::prelude::*;
use beet_action::prelude::*;
use core::time::Duration;

/// A line of text in the picture showing the [`Cues`] of each action running
/// in its tree, ie `<Subtitles x="50" y="90"/>`.
///
/// As a run beside cues starts, its cues are scheduled on the clock as
/// changes of each subtitle's `TextShape.text`, its words at a cue's start
/// and nothing at its end, so a bake records them as any change is and a
/// frame, an animated svg or a video shows them with no player of its own.
/// A run's end withdraws what it scheduled past it, its showing cue cleared,
/// so a run cut short, ie by a `Race`, leaves no words behind, and what
/// another run scheduled stays. Where two captioned runs overlap the newest
/// begun change shows, as of any two changes, and the cues are carried beside
/// the picture as WebVTT too ([`WebVttRenderer`]).
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(TextShape)]
pub struct Subtitles;

/// The cues a run of a captioned action scheduled, so its end withdraws
/// them.
#[derive(Debug, Clone, Component)]
#[component(storage = "SparseSet")]
struct SubtitlesRun {
	/// The clock they were scheduled on.
	clock: Entity,
	/// When on the clock each of its changes begins.
	scheduled: Vec<Duration>,
	/// The text of each subtitle shown.
	texts: Vec<LiveAddress>,
}

impl Subtitles {
	/// Registers subtitles and their scheduling as captioned runs start
	/// and end.
	pub(crate) fn register(app: &mut App) {
		app.register_type::<Self>()
			.add_observer(Self::on_start)
			.add_observer(Self::on_end);
	}

	/// The text of a subtitle as a tween names it.
	fn text_field() -> TweenField {
		TweenField::parse("TextShape.text")
			.unwrap_or_else(|_| unreachable!("a well formed field"))
	}

	/// As a run beside cues starts, schedules them on each subtitle in its
	/// tree.
	fn on_start(
		ev: On<StartRunning<()>>,
		mut commands: Commands,
		cues: Query<&Cues>,
	) {
		let action = ev.event().entity;
		let Ok(cues) = cues.get(action) else {
			return;
		};
		let cues = cues.clone();
		commands.queue(move |world: &mut World| {
			if let Err(err) = Self::schedule(world, action, cues) {
				world.handle_command_error::<Self>(err);
			}
		});
	}

	/// As a captioned run ends, early or not, withdraws what it scheduled
	/// past now.
	fn on_end(
		ev: On<Remove<Running<Outcome>>>,
		mut commands: Commands,
		runs: Query<&SubtitlesRun>,
	) {
		let action = ev.event().event_target();
		let Ok(run) = runs.get(action) else {
			return;
		};
		let run = run.clone();
		commands.queue(move |world: &mut World| {
			if let Ok(mut entity) = world.get_entity_mut(action) {
				entity.remove::<SubtitlesRun>();
			}
			if let Err(err) = run.withdraw(world, action) {
				world.handle_command_error::<Self>(err);
			}
		});
	}

	/// Schedules `cues` of the run of `action` on each subtitle in its tree.
	fn schedule(world: &mut World, action: Entity, cues: Cues) -> Result {
		let shown = Self::in_tree(world, action);
		if shown.is_empty() || cues.cues.is_empty() {
			return Ok(());
		}
		let (clock, began) =
			world.with_state::<ClockQuery, _>(|clocks| -> Result<_> {
				(clocks.clock(action)?, clocks.now(action)?).xok()
			})?;
		// each cue's words at its start, and nothing at its end unless the
		// next begins there
		let mut sets = Vec::new();
		for (index, cue) in cues.cues.iter().enumerate() {
			sets.push((began + cue.start, cue.text.as_str()));
			let next = cues.cues.get(index + 1);
			if next.is_none_or(|next| next.start != cue.end) {
				sets.push((began + cue.end, ""));
			}
		}
		let field = Self::text_field();
		let mut texts = Vec::new();
		for subtitle in shown {
			let address = LiveAddress {
				entity: subtitle,
				field: field.clone(),
			};
			let base = field.target(world, subtitle).read(world)?;
			for (time, text) in &sets {
				Self::set(
					world,
					clock,
					action,
					&address,
					base.clone(),
					*time,
					text,
				)?;
			}
			texts.push(address);
		}
		world.entity_mut(action).insert(SubtitlesRun {
			clock,
			scheduled: sets.iter().map(|(time, _)| *time).collect(),
			texts,
		});
		Ok(())
	}

	/// Sets the text at `address` to `text` at `time`.
	fn set(
		world: &mut World,
		clock: Entity,
		action: Entity,
		address: &LiveAddress,
		base: Option<Value>,
		time: Duration,
		text: &str,
	) -> Result {
		TimelinePlayer::push(
			world,
			clock,
			action,
			address.clone(),
			base,
			Segment::new(Value::str(text), Value::str(text))
				.starting(time)
				.lasting(Duration::ZERO),
		)
	}

	/// Every subtitle in the tree `entity` sits in.
	fn in_tree(world: &mut World, entity: Entity) -> Vec<Entity> {
		world
			.with_state::<(Query<&ChildOf>, Query<&Children>, Query<(), With<Self>>), _>(
				|(parents, children, subtitles)| {
					let root = parents.root_ancestor(entity);
					core::iter::once(root)
						.chain(children.iter_descendants(root))
						.filter(|entity| subtitles.contains(*entity))
						.collect()
				},
			)
	}
}

impl SubtitlesRun {
	/// Withdraws what the run of `action` scheduled past its clock's time,
	/// leaving what other runs scheduled, and clears a subtitle showing its
	/// words now.
	fn withdraw(&self, world: &mut World, action: Entity) -> Result {
		let Some(now) = world.get::<RunClock>(self.clock).map(RunClock::now)
		else {
			return Ok(());
		};
		let scheduled = |start: Duration| self.scheduled.contains(&start);
		for address in &self.texts {
			TimelinePlayer::withdraw(world, self.clock, address, scheduled);
			let shown =
				TimelinePlayer::active_start(world, self.clock, address);
			if shown.is_some_and(scheduled)
				&& world.get_entity(address.entity).is_ok()
			{
				Subtitles::set(
					world, self.clock, action, address, None, now, "",
				)?;
			}
		}
		Ok(())
	}
}
