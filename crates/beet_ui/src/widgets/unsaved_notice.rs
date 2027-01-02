//! [`UnsavedNotice`]: the [`Notice`] saying how many edits on a surface are not
//! saved, and why the newest failed.
use super::save_place_told::SaveFailureTold;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// A [`Notice`] on a surface while any record shown there carries an edit its
/// owner's layer does not hold ([`UnsavedRecord`]), ie a write the line dropped
/// before it landed. It stays for as long as an edit is unsaved, reads its
/// number from the marks and the newest reason from the last failed save, and
/// goes as the last mark does, never on a timer or a reconnect alone.
///
/// One per surface, the runtime's own, drawn by no page. A person may fold it
/// to its count alone so it never sits over what they are typing on a phone.
#[derive(Debug, Component)]
pub(super) struct UnsavedNotice {
	/// The surface it speaks of.
	surface: Entity,
}

/// On a surface: why its newest unsaved save was not made, in words for a
/// person ([`SaveFailureTold::reason`]).
#[derive(Debug, Clone, Component)]
pub(super) struct NewestUnsavedReason(SmolStr);

/// On an [`UnsavedNotice`] folded to its count alone.
#[derive(Debug, Component)]
struct Folded;

/// A part of an [`UnsavedNotice`] a system keeps in step with the marks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
enum UnsavedNoticePart {
	/// How many edits are unsaved, shown folded or not, spoken by no reader so
	/// a changing count is not said again.
	Count,
	/// Why the newest failed, the one line a reader is told, once as it first
	/// shows and again only where the reason changes.
	Reason,
	/// The button that folds it away and back.
	Fold,
}

impl UnsavedNotice {
	/// The class it carries.
	const CLASS: ClassName = ClassName::new_static("unsaved-notice");

	/// Observer: remember why the newest save on a surface was not made, so the
	/// notice can say it ([`UserSaveFailed`]).
	fn failed(
		ev: On<UserSaveFailed>,
		surfaces: SurfaceQuery,
		mut commands: Commands,
	) {
		if let Some(surface) = surfaces.surface_of(ev.entity) {
			commands.entity(surface).try_insert(NewestUnsavedReason(
				SaveFailureTold::reason(&ev.error).into(),
			));
		}
	}

	/// System: show, keep in step, or take away a surface's notice by the marks
	/// it has now. One record's several marked elements count once.
	fn reconcile(
		holders: Query<(Entity, &Record), With<UnsavedRecord>>,
		surfaces: SurfaceQuery,
		reasons: Query<&NewestUnsavedReason>,
		notices: Query<(Entity, &UnsavedNotice, Has<Folded>)>,
		parts: Query<(Entity, &UnsavedNoticePart, &ChildOf, Option<&Children>)>,
		drafts: AncestorQuery<(&Draft, Has<DraftSaveFailed>)>,
		mut nodes: ParamSet<(ElementQueryMut, Query<&mut Value>)>,
		mut commands: Commands,
	) {
		let counts = Self::counts(&holders, &surfaces, &drafts);
		// a notice for each surface with unsaved marks, drawn once
		for surface in counts.keys() {
			if !notices
				.iter()
				.any(|(_, notice, _)| notice.surface == *surface)
			{
				Self::draw(&mut commands, *surface);
			}
		}
		for (entity, notice, folded) in notices.iter() {
			let Some(count) = counts.get(&notice.surface).copied() else {
				commands.entity(entity).try_despawn();
				commands
					.entity(notice.surface)
					.try_remove::<NewestUnsavedReason>();
				continue;
			};
			let reason =
				reasons.get(notice.surface).ok().map(|held| held.0.as_str());
			Self::fill(entity, count, folded, reason, &parts, &mut nodes);
		}
	}

	/// The number of distinct unsaved records on each surface: an inline one
	/// counts by its entity, a placed one by its id, so two copies of a record
	/// are one edit.
	fn counts(
		holders: &Query<(Entity, &Record), With<UnsavedRecord>>,
		surfaces: &SurfaceQuery,
		drafts: &AncestorQuery<(&Draft, Has<DraftSaveFailed>)>,
	) -> HashMap<Entity, usize> {
		let mut per_surface: HashMap<Entity, HashSet<RecordKey>> = default();
		for (entity, record) in holders.iter() {
			// a draft holds its edit on purpose, left out until a save of it was
			// tried and failed, when the draft carries DraftSaveFailed
			if let Ok((_, false)) = drafts.get(entity) {
				continue;
			}
			if let Some(surface) = surfaces.surface_of(entity) {
				let key = match record.id.clone() {
					Some(id) => RecordKey::Placed(id),
					None => RecordKey::Inline(entity),
				};
				per_surface.entry(surface).or_default().insert(key);
			}
		}
		per_surface
			.into_iter()
			.map(|(surface, keys)| (surface, keys.len()))
			.collect()
	}

	/// Spawn a surface's notice, its count and reason empty for the system to
	/// fill, so a reader is told the reason as it is added and not at the spawn.
	fn draw(commands: &mut Commands, surface: Entity) {
		Notice::show(
			commands,
			surface,
			(Self { surface }, rsx! {
				<div {(
					Classes::new([Self::CLASS]),
					Attribute::bundle("aria-label", "Unsaved edits"),
				)}>
					<p {UnsavedNoticePart::Count}>""</p>
					<p {(
						UnsavedNoticePart::Reason,
						Attribute::bundle("role", "status"),
					)}>""</p>
					<button
						type="button"
						{(UnsavedNoticePart::Fold, OnSpawn::observe(Self::toggle))}
					>""</button>
				</div>
			}),
		);
	}

	/// Set the count, the reason and the fold button of `notice`, hiding the
	/// reason while it is folded, each word changed only where it differs so a
	/// reader is not told again for nothing.
	fn fill(
		notice: Entity,
		count: usize,
		folded: bool,
		reason: Option<&str>,
		parts: &Query<(
			Entity,
			&UnsavedNoticePart,
			&ChildOf,
			Option<&Children>,
		)>,
		nodes: &mut ParamSet<(ElementQueryMut, Query<&mut Value>)>,
	) {
		let text = |part: &UnsavedNoticePart| match part {
			UnsavedNoticePart::Count if count == 1 => {
				"1 unsaved edit".to_string()
			}
			UnsavedNoticePart::Count => format!("{count} unsaved edits"),
			UnsavedNoticePart::Reason => match reason {
				Some(reason) => format!("Not saved: {reason}"),
				None => "Not saved".to_string(),
			},
			UnsavedNoticePart::Fold if folded => "Show".to_string(),
			UnsavedNoticePart::Fold => "Hide".to_string(),
		};
		// the reason text is added to the empty status a reader already knows, so
		// it is spoken once as it first shows and not again at each render
		for (entity, part, _, children) in parts
			.iter()
			.filter(|(_, _, parent, _)| parent.parent() == notice)
		{
			let value = Value::str(text(part));
			for child in children.into_iter().flatten() {
				if let Ok(mut held) = nodes.p1().get_mut(*child) {
					held.set_if_neq(value.clone());
				}
			}
			// the reason is the one part folding hides
			if *part == UnsavedNoticePart::Reason
				&& let Ok(mut element) = nodes.p0().get_mut(entity)
			{
				match folded {
					true if !element.contains_attribute("hidden") => {
						element.set_attribute("hidden", "");
					}
					false if element.contains_attribute("hidden") => {
						element.remove_attribute("hidden");
					}
					_ => {}
				}
			}
		}
	}

	/// Observer: the person folds the notice away, or back.
	fn toggle(
		ev: On<PointerUp>,
		notices: AncestorQuery<(Entity, Has<Folded>), With<UnsavedNotice>>,
		mut commands: Commands,
	) {
		if let Ok((entity, folded)) = notices.get(ev.event_target()) {
			let mut entity = commands.entity(entity);
			match folded {
				true => {
					entity.remove::<Folded>();
				}
				false => {
					entity.insert(Folded);
				}
			}
		}
	}
}

/// What distinguishes one unsaved record from another when counting.
#[derive(PartialEq, Eq, Hash)]
enum RecordKey {
	/// A placed record, by its id, so its copies count once.
	Placed(RecordId),
	/// An inline record, by the entity it lives on.
	Inline(Entity),
}

/// Shows an [`UnsavedNotice`] while any edit on a surface is unsaved.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct UnsavedNoticePlugin;

impl Plugin for UnsavedNoticePlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(UnsavedNotice::failed).add_systems(
			Update,
			UnsavedNotice::reconcile.run_if(
				|holders: Query<(), (With<UnsavedRecord>, With<Record>)>,
				 notices: Query<(), With<UnsavedNotice>>| {
					!holders.is_empty() || !notices.is_empty()
				},
			),
		);
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_scene::prelude::*;

	/// The words every shown notice carries, so a count and a reason can be
	/// looked for, settling the draw then the fill.
	fn shown(world: &mut World) -> Vec<String> {
		for _ in 0..4 {
			world.update_local();
		}
		world
			.query_once::<&Value>()
			.into_iter()
			.map(|value| value.to_string())
			.collect()
	}

	/// The notice stays for as long as the edit is unsaved, not on a timer and
	/// not cleared by a reconnect, and goes once a write lands.
	#[beet_core::test]
	fn stays_until_a_write_lands_not_on_a_timer() {
		let mut world =
			(TemplatePlugin, RecordPlugin, BsxDefaultsPlugin).into_world();
		world.init_resource::<Time>();
		// a record on a surface showing an edit its layer could not be reached for
		let surface = world.spawn_empty().id();
		let page = world.spawn(SurfaceRef(surface)).id();
		let collection = nsid!("com.example.todo");
		let key = Rkey::parse("3lf2a7kq3xc2a").unwrap();
		let holder = world
			.spawn((
				ChildOf(page),
				Record::named(collection.clone(), key.clone()),
				UnsavedRecord,
			))
			.id();
		let error = RecordFailure::new(
			RecordId::named(collection, key),
			Owner::Package,
			RecordFailureKind::Unreachable,
			"timed out",
		);
		world.trigger(UserSaveFailed {
			entity: holder,
			error: CloneError::new(error),
		});
		world.flush();

		// it shows, with both the count and why the newest failed
		let texts = shown(&mut world);
		texts
			.iter()
			.any(|text| text.contains("1 unsaved edit"))
			.xpect_true();
		texts
			.iter()
			.any(|text| {
				text.contains("Not saved: ")
					&& text.contains("can't be read just now")
			})
			.xpect_true();

		// not a timer: still there well past the eight seconds the toast went at
		world
			.resource_mut::<Time>()
			.advance_by(Duration::from_secs(9));
		shown(&mut world)
			.iter()
			.any(|text| text.contains("1 unsaved edit"))
			.xpect_true();

		// the line comes back: nothing has saved, so it stays
		shown(&mut world)
			.iter()
			.any(|text| text.contains("1 unsaved edit"))
			.xpect_true();

		// a write lands, the mark goes, and so does the notice
		world.entity_mut(holder).remove::<UnsavedRecord>();
		shown(&mut world)
			.iter()
			.any(|text| text.contains("unsaved edit"))
			.xpect_false();
	}

	/// A draft holds its edit on purpose, so a record it holds raises no notice
	/// though it is marked unsaved, until a save of it is tried and fails, when
	/// the draft carries [`DraftSaveFailed`] and its records count.
	#[beet_core::test]
	fn a_draft_counts_only_once_its_save_failed() {
		let mut world =
			(TemplatePlugin, RecordPlugin, BsxDefaultsPlugin).into_world();
		let surface = world.spawn_empty().id();
		let page = world.spawn(SurfaceRef(surface)).id();
		let draft = world.spawn((ChildOf(page), Draft)).id();
		let collection = nsid!("com.example.todo");
		let key = Rkey::parse("3lf2a7kq3xc2a").unwrap();
		// the draft holds an edit of the record, marked unsaved as a draft's is
		world.spawn((
			ChildOf(draft),
			Record::named(collection, key),
			UnsavedRecord,
		));
		// held on purpose, so no notice
		shown(&mut world)
			.iter()
			.any(|text| text.contains("unsaved edit"))
			.xpect_false();
		// a save of it was tried and failed, so now it counts
		world.entity_mut(draft).insert(DraftSaveFailed);
		shown(&mut world)
			.iter()
			.any(|text| text.contains("1 unsaved edit"))
			.xpect_true();
	}
}
