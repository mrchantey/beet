//! [`EditHistory`], a scene editor's edits kept as a timeline in wall time,
//! whose seek is undo and redo.
use crate::prelude::*;
use beet_core::prelude::*;
use core::time::Duration;

/// A scene editor's edits to one document, kept as a [`Timeline`] in wall
/// time whose seek is undo and redo: a record built by code, held beside the
/// open scene in its session and ending with it.
///
/// Each edit applied to the document is one timestamp, the patch ops its
/// [`SceneDiff`] spells, so one undo reverts one edit whole, however many
/// ops it made. The history holds no inverse: an instant is its scene with
/// every edit begun by then applied ([`TimelineSampler`]), so an undo is a
/// sample at the timestamp before. An edit made after an undo drops every
/// timestamp after it, a linear history, and once more than
/// [`Self::KEEP`] are kept the oldest folds into its scene.
///
/// A change the diff cannot spell, or whose patches do not rebuild the
/// edited document, restarts the history at the edited document, so an undo
/// never crosses an edit it cannot replay.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// let world = TimelinePlugin::world();
/// let types = SampleTypes::of(&world);
/// let hue = |hue: u64| {
/// 	SceneBody::root(EntityBody::from(
/// 		value!({ "org.beet.ui#theme": { "hue": hue } })
/// 			.as_map()
/// 			.unwrap()
/// 			.clone(),
/// 	))
/// };
/// let mut history = EditHistory::new(hue(1));
/// history.record(&hue(1), &hue(2), "main.bsx", &types);
/// history.can_undo().xpect_true();
/// let undone = history.undone().unwrap();
/// history.sample(undone, &types).unwrap().xpect_eq(hue(1));
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Debug, Clone, PartialEq)]
pub struct EditHistory {
	/// The wall time its timeline begins at.
	began: Timestamp,
	/// The document as it was before the oldest edit kept.
	scene: SceneBody,
	/// Every edit kept, each at the instant it was made.
	timeline: Timeline,
	/// The instant shown, the timeline's end unless an undo moved it.
	cursor: Duration,
}

impl EditHistory {
	/// How many edits a history keeps at most, the oldest folding into its
	/// scene past it.
	pub const KEEP: usize = 1000;

	/// The least time between two edits, the wall clock's resolution, so
	/// edits made within one tick of it keep their own timestamps.
	const STEP: Duration = Duration::from_millis(1);

	/// A history of `scene` with no edits yet, beginning now.
	pub fn new(scene: SceneBody) -> Self {
		Self {
			began: Timestamp::now(),
			scene,
			timeline: default(),
			cursor: Duration::ZERO,
		}
	}

	/// The document as it was before the oldest edit kept.
	pub fn scene(&self) -> &SceneBody { &self.scene }

	/// Every edit kept, each at the instant it was made.
	pub fn timeline(&self) -> &Timeline { &self.timeline }

	/// The instant shown.
	pub fn cursor(&self) -> Duration { self.cursor }

	/// Whether an edit is shown, so an undo has one to revert.
	pub fn can_undo(&self) -> bool { self.shown() > 0 }

	/// Whether an undone edit waits, so a redo has one to apply.
	pub fn can_redo(&self) -> bool {
		self.shown() < self.timeline.edits().len()
	}

	/// Where an undo moves the cursor, the timestamp before the last shown,
	/// zero before the first, `None` where no edit is shown.
	pub fn undone(&self) -> Option<Duration> {
		match self.shown() {
			0 => None,
			1 => Some(Duration::ZERO),
			shown => Some(self.timeline.edits()[shown - 2].0),
		}
	}

	/// Where a redo moves the cursor, the first timestamp after it, `None`
	/// where no undone edit waits.
	pub fn redone(&self) -> Option<Duration> {
		self.timeline
			.edits()
			.get(self.shown())
			.map(|(time, _)| *time)
	}

	/// How many timestamps the cursor shows.
	fn shown(&self) -> usize {
		self.timeline
			.edits()
			.partition_point(|(time, _)| *time <= self.cursor)
	}

	/// Shows the instant `cursor`, once the document holds it.
	pub fn seek(&mut self, cursor: Duration) { self.cursor = cursor; }

	/// The document at `cursor`: its scene with every edit begun by then
	/// applied.
	///
	/// ## Errors
	/// Errors where the timeline does not sample over its scene, which a
	/// history built by [`Self::record`] always does.
	pub fn sample(
		&self,
		cursor: Duration,
		types: &SampleTypes,
	) -> Result<SceneBody> {
		TimelineSampler::new(
			&self.timeline,
			&TimelineBodies::new(self.scene.clone()),
			types,
		)?
		.sample(cursor)?
		.body
		.xok()
	}

	/// Records the edit turning `before`, the document `scene` as the cursor
	/// shows it, into `after`, now: the patch ops their diff spells, at one
	/// timestamp, every timestamp after the cursor dropped. Where the diff
	/// cannot spell the edit the history restarts at `after`.
	pub fn record(
		&mut self,
		before: &SceneBody,
		after: &SceneBody,
		scene: &str,
		types: &SampleTypes,
	) {
		let Some(ops) = Self::ops(before, after, scene, types) else {
			debug!(
				"an edit of `{scene}` no patch spells restarts its edit history"
			);
			*self = Self::new(after.clone());
			return;
		};
		if ops.is_empty() {
			return;
		}
		self.timeline.truncate_after(self.cursor);
		let elapsed = Timestamp::now().millis() - self.began.millis();
		let time = Duration::from_millis(elapsed.max(0) as u64).max(
			self.timeline
				.edits()
				.last()
				.map_or(Self::STEP, |(last, _)| *last + Self::STEP),
		);
		for (target, op) in ops {
			self.timeline.push(time, TimelineEdit::Patch { target, op });
		}
		self.cursor = time;
		self.fold(types);
	}

	/// The ops turning `before` into `after`, in the order a layer applies
	/// them, `None` where their diff spells no patch for a change or the
	/// ops applied do not rebuild `after`.
	fn ops(
		before: &SceneBody,
		after: &SceneBody,
		scene: &str,
		types: &SampleTypes,
	) -> Option<Vec<(SceneAddress, PatchOp)>> {
		let spelled = SceneDiff::new(before, after).patches(scene);
		if !spelled.unspellable.is_empty() {
			return None;
		}
		let mut ops = spelled
			.patches
			.into_iter()
			.map(|patch| {
				(patch.target().clone().without_scene(), patch.op().clone())
			})
			.collect::<Vec<_>>();
		ops.sort_by_key(|(target, op)| ResolvedScene::op_order(target, op));
		let mut rebuilt = before.clone();
		Self::apply(&mut rebuilt, &ops, types);
		SceneDiff::new(&rebuilt, after).is_empty().then_some(ops)
	}

	/// Folds the oldest timestamps into the scene while more than
	/// [`Self::KEEP`] are kept.
	fn fold(&mut self, types: &SampleTypes) {
		while self.timeline.edits().len() > Self::KEEP {
			let Some((_, edits)) = self.timeline.pop_first() else {
				return;
			};
			let ops = edits
				.into_iter()
				.filter_map(|edit| match edit {
					TimelineEdit::Patch { target, op } => Some((target, op)),
					_ => None,
				})
				.collect::<Vec<_>>();
			Self::apply(&mut self.scene, &ops, types);
		}
	}

	/// Applies `ops` to `body` in order, as a timeline samples them.
	fn apply(
		body: &mut SceneBody,
		ops: &[(SceneAddress, PatchOp)],
		types: &SampleTypes,
	) {
		let registry = types.registry();
		for (target, op) in ops {
			ResolvedScene::apply_op(
				body,
				target,
				op,
				SchemaResolver::default()
					.with_types(&registry)
					.with_def_ids(types.def_ids()),
			);
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use core::time::Duration;

	const THEME: &str = "org.beet.ui#theme";

	fn types() -> SampleTypes { SampleTypes::of(&TimelinePlugin::world()) }

	fn key(text: &str) -> EntityKey { EntityKey::parse(text).unwrap() }

	/// A root holding `hue`, a child `a` and an attribute-free child `b`.
	fn scene(hue: u64) -> SceneBody {
		let mut scene = SceneBody::root(EntityBody::from(
			value!({ THEME: { "hue": hue } }).as_map().unwrap().clone(),
		));
		for child in ["0/a.0", "0/b.0"] {
			scene.entities.insert(key(child), child_of("0"));
		}
		scene
	}

	fn child_of(parent: &str) -> EntityBody {
		EntityBody::from(Map::new([(
			DefId::of::<ChildOf>().as_str(),
			key(parent).reference(),
		)]))
	}

	/// Each edit after the last, recorded, answering the bodies in order.
	fn record_each(
		history: &mut EditHistory,
		edits: Vec<SceneBody>,
	) -> Vec<SceneBody> {
		let types = types();
		let mut bodies = vec![history.scene().clone()];
		for after in edits {
			history.record(bodies.last().unwrap(), &after, "main.bsx", &types);
			bodies.push(after);
		}
		bodies
	}

	/// An undo shows the body before the last edit, a redo the one after.
	fn undo(history: &mut EditHistory) -> SceneBody {
		let cursor = history.undone().unwrap();
		history.seek(cursor);
		history.sample(cursor, &types()).unwrap()
	}

	fn redo(history: &mut EditHistory) -> SceneBody {
		let cursor = history.redone().unwrap();
		history.seek(cursor);
		history.sample(cursor, &types()).unwrap()
	}

	/// An insert, a set, a move and a remove, undone in reverse order and
	/// redone in order, each a body the editor held.
	#[beet_core::test]
	fn undoes_and_redoes_each_edit() {
		let inserted = ScenePatch::insert_key(&key("0/a.0"));
		let mut edits = Vec::new();
		let mut body = scene(1);
		body.entities.insert(inserted.clone(), child_of("0/a.0"));
		edits.push(body.clone());
		body.entities[&key("0")].insert(THEME, value!({ "hue": 2 }));
		edits.push(body.clone());
		// `b` moves before `a`
		let moved = body.entities.shift_remove(&key("0/b.0")).unwrap();
		body.entities.shift_insert(1, key("0/b.0"), moved);
		edits.push(body.clone());
		body.entities.shift_remove(&inserted);
		edits.push(body.clone());

		let mut history = EditHistory::new(scene(1));
		let bodies = record_each(&mut history, edits);
		history.timeline().edits().len().xpect_eq(4);
		history.can_redo().xpect_false();
		for expected in bodies.iter().rev().skip(1) {
			SceneDiff::new(&undo(&mut history), expected)
				.is_empty()
				.xpect_true();
		}
		history.can_undo().xpect_false();
		for expected in bodies.iter().skip(1) {
			SceneDiff::new(&redo(&mut history), expected)
				.is_empty()
				.xpect_true();
		}
		history.can_redo().xpect_false();
	}

	/// An edit after an undo drops the edit it undid.
	#[beet_core::test]
	fn an_edit_after_an_undo_drops_the_redo() {
		let mut history = EditHistory::new(scene(1));
		record_each(&mut history, vec![scene(2), scene(3)]);
		undo(&mut history).xpect_eq(scene(2));
		history.record(&scene(2), &scene(4), "main.bsx", &types());
		history.can_redo().xpect_false();
		history.timeline().edits().len().xpect_eq(2);
		undo(&mut history).xpect_eq(scene(2));
	}

	/// Past [`EditHistory::KEEP`] edits the oldest folds into its scene.
	#[beet_core::test]
	fn folds_the_oldest_past_its_cap() {
		let mut history = EditHistory::new(scene(0));
		record_each(
			&mut history,
			(1..=EditHistory::KEEP as u64 + 2).map(scene).collect(),
		);
		history.timeline().edits().len().xpect_eq(EditHistory::KEEP);
		history.scene().clone().xpect_eq(scene(2));
		history
			.sample(Duration::ZERO, &types())
			.unwrap()
			.xpect_eq(scene(2));
	}

	/// A change no patch spells, an entity no device keyed, restarts the
	/// history at the edited body.
	#[beet_core::test]
	fn an_unspelled_edit_restarts() {
		let mut history = EditHistory::new(scene(1));
		record_each(&mut history, vec![scene(2)]);
		let mut unkeyed = scene(2);
		unkeyed.entities.insert(key("0/c.0"), child_of("0"));
		history.record(&scene(2), &unkeyed, "main.bsx", &types());
		history.can_undo().xpect_false();
		history.scene().clone().xpect_eq(unkeyed);
	}
}
