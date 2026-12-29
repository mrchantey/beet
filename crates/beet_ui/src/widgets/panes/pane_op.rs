//! [`PaneOp`], every way a user arranges panes, and what each writes.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// A side of a pane.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Default)]
pub enum PaneSide {
	/// Toward the first column.
	Left,
	/// Toward the last column.
	#[default]
	Right,
	/// Toward the top of its column.
	Up,
	/// Toward the bottom of its column.
	Down,
}

/// What a user asks of a [`Pane`], by [`ArrangePane`] or by activating the
/// control carrying it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, NeedsRuntime)]
#[component(on_add = hook_ext::observe(PaneOp::on_activate))]
pub enum PaneOp {
	/// Focus the pane on that side of it, or it where there is none.
	Focus(PaneSide),
	/// Move it: up and down past the pane there, and left and right out of its
	/// column to one of its own, or where it is alone into the column there.
	Move(PaneSide),
	/// Move its right edge left or right, or its lower edge up or down, the
	/// panes past it giving or taking the room. With none past it, its left or
	/// upper edge.
	Resize(PaneSide),
	/// Show the next tab of its column, the first after the last.
	ShowNextTab,
	/// Show the previous tab of its column, the last before the first.
	ShowPreviousTab,
	/// Make its column tabs showing it, or a stack again.
	ToggleTabs,
	/// Show and focus it, opening it again where it was closed.
	Show,
	/// Close it, focusing the one beside it. What it shows goes on without it:
	/// one whose [`Pane::history`] shows a [`Subject`] that is here, or still
	/// loading one it was opened on, is kept closed, to be shown again, and any
	/// other is gone, its record deleted.
	Close,
	/// Show the page of its [`Pane::history`] behind the one it shows, nothing
	/// where there is none.
	Back,
	/// Show the page of its [`Pane::history`] ahead of the one it shows, nothing
	/// where there is none.
	Forward,
	/// End the [`Subject`] it shows, as its owner alone may, its view taking the
	/// lease. The pane stays, showing that it is gone.
	EndSubject,
	/// Focus the first control of the page's [`PaneMenu`], whatever pane it is
	/// asked of.
	FocusMenu,
}

/// A page holding one boots its runtime at once, which arranges.
impl NeedsRuntime for PaneOp {}

impl PaneOp {
	/// Observer: an activated control asks for its operation.
	fn on_activate(
		ev: On<PointerUp>,
		ops: Query<&PaneOp>,
		mut commands: Commands,
	) {
		let entity = ev.event_target();
		if let Ok(op) = ops.get(entity) {
			commands.trigger(ArrangePane { entity, op: *op });
		}
	}
}

/// Asks for `op` of the pane around `entity`, or where it is in none, ie a
/// control of the page's own, of the [`CurrentPane`] of the page's [`Panes`].
#[derive(Debug, Clone, EntityEvent)]
pub struct ArrangePane {
	/// The pane, an entity in it, or any other of the page.
	pub entity: Entity,
	/// What is asked.
	pub op: PaneOp,
}

/// Observer: arranges the pane asked of.
pub(super) fn arrange_pane(
	ev: On<ArrangePane>,
	panes: PaneQuery,
	tabs: Query<&PaneTab>,
	showing: Query<(), With<SubjectRef>>,
	subjects: Query<&Subject>,
	loading: Query<(), With<Loading>>,
	leased: Query<(), With<LeaseHolderOf>>,
	tree: RenderTreeQuery,
	mut commands: Commands,
) {
	if ev.op == PaneOp::FocusMenu {
		if let Some(control) = panes.first_of_menu(ev.entity) {
			commands.trigger(RequestFocus { entity: control });
		}
		return;
	}
	// a tab is of the pane it names, whichever one it is drawn in
	let Some(pane) = tabs
		.get(ev.entity)
		.map(|tab| tab.0)
		.ok()
		.or_else(|| panes.acted_on(ev.entity))
	else {
		return;
	};
	let Some(container) = panes.container_of(pane) else {
		return;
	};
	let mut layout = PaneLayout(panes.columns(container));
	let Some((column, row)) = layout.place_of(pane) else {
		// a closed pane sits nowhere, so is only shown again
		if ev.op == PaneOp::Show {
			layout.reopen(pane, panes.get(pane));
			layout.write(&mut commands);
			commands.entity(pane).try_insert(FocusPane);
		}
		return;
	};
	let focus = match ev.op {
		// with none on that side it is the pane itself, so one alone is
		// reached from the menu, or as a page opens with nothing focused
		PaneOp::Focus(side) => layout.beside(column, row, side).or_else(|| {
			(panes.pane_of(ev.entity) != Some(pane)).then_some(pane)
		}),
		PaneOp::Move(side) => {
			layout.shift(column, row, side);
			Some(pane)
		}
		PaneOp::Resize(side) => {
			layout.resize(column, row, side);
			None
		}
		PaneOp::ShowNextTab => layout.step_tab(column, 1),
		PaneOp::ShowPreviousTab => layout.step_tab(column, -1),
		PaneOp::ToggleTabs => {
			let column = &mut layout.0[column];
			column.tabbed = !column.tabbed;
			column.shown = row;
			Some(pane)
		}
		PaneOp::Show => Some(pane),
		PaneOp::FocusMenu => None,
		PaneOp::Back | PaneOp::Forward => {
			let is_back = ev.op == PaneOp::Back;
			let goes = panes.get(pane).is_some_and(|pane| match is_back {
				true => pane.history.can_go_back(),
				false => pane.history.can_go_forward(),
			});
			if goes {
				write(&mut commands, pane, move |pane| {
					match is_back {
						true => pane.history.back(),
						false => pane.history.forward(),
					};
				});
			}
			goes.then_some(pane)
		}
		PaneOp::EndSubject => {
			if let Some(view) = tree
				.iter_descendants_inclusive(pane)
				.find(|entity| showing.contains(*entity))
			{
				commands
					.queue(move |world: &mut World| end_subject(world, view));
			}
			None
		}
		PaneOp::Close => {
			let next = layout.close(column, row);
			let content =
				tree.iter_descendants_inclusive(pane).collect::<Vec<_>>();
			// a view nobody sees types into nothing
			for view in content.iter().filter(|view| leased.contains(**view)) {
				commands.entity(*view).try_remove::<LeaseHolderOf>();
			}
			// what is still loading may be the page of one that runs
			let is_opened =
				panes.get(pane).is_some_and(|pane| pane.opener().is_some());
			let is_kept = content.iter().any(|entity| {
				showing.contains(*entity)
					|| (is_opened && loading.contains(*entity))
			}) || panes.get(pane).is_some_and(|pane| {
				pane.history.entries.iter().any(|entry| {
					subjects.iter().any(|subject| entry.shows(&subject.key))
				})
			});
			match (is_kept, panes.record_of(pane)) {
				(true, _) => {
					write(&mut commands, pane, |pane| pane.closed = true)
				}
				(false, Some((entity, _))) => {
					commands.trigger(DeleteRecord { entity })
				}
				(false, None) => commands.entity(pane).try_despawn(),
			}
			next
		}
	};
	// a pane focused is the one its tabs show
	if let Some((column, row)) = focus.and_then(|pane| layout.place_of(pane)) {
		layout.0[column].shown = row;
	}
	layout.write(&mut commands);
	if let Some(focus) = focus {
		commands.entity(focus).try_insert(FocusPane);
	}
}

/// Ends the subject `view` shows as whoever is at its surface, its lease taken
/// first, so the view that ends one is the view that holds it.
fn end_subject(world: &mut World, view: Entity) -> Result {
	world.with_state::<LeaseQuery, _>(|mut leases| {
		let caller = leases.caller(view);
		leases.take(view, &caller)
	})?;
	world.with_state::<LeaseQuery, _>(|mut leases| {
		let caller = leases.caller(view);
		leases.end(view, &caller)
	})
}

/// Queues `func` on the [`Pane`] of `entity`, marking it changed only where
/// that changes it.
fn write(
	commands: &mut Commands,
	entity: Entity,
	func: impl 'static + Send + Sync + FnOnce(&mut Pane),
) {
	commands.entity(entity).queue_silenced(
		move |mut entity: EntityWorldMut| {
			if let Some(mut pane) = entity.get_mut::<Pane>() {
				let mut next = pane.clone();
				func(&mut next);
				pane.set_if_neq(next);
			}
		},
	);
}

/// The columns of a [`Panes`] as an operation rearranges them.
struct PaneLayout(Vec<PaneColumn>);

impl PaneLayout {
	/// How far one resize moves an edge, of the row or the column it divides.
	const RESIZE_STEP: f32 = 0.05;

	/// The column and row `pane` is at.
	fn place_of(&self, pane: Entity) -> Option<(usize, usize)> {
		self.0.iter().enumerate().find_map(|(idx, column)| {
			let row =
				column.panes.iter().position(|(other, _)| *other == pane)?;
			Some((idx, row))
		})
	}

	/// The pane on `side` of the one at `column` and `row`. Across columns it
	/// is the tab shown there, or of a stack the pane level with the middle of
	/// this one.
	fn beside(
		&self,
		column: usize,
		row: usize,
		side: PaneSide,
	) -> Option<Entity> {
		let from = &self.0[column];
		let to = match side {
			PaneSide::Up | PaneSide::Down if from.tabbed => return None,
			PaneSide::Up => return from.pane(row.checked_sub(1)?),
			PaneSide::Down => return from.pane(row + 1),
			PaneSide::Left => self.0.get(column.checked_sub(1)?)?,
			PaneSide::Right => self.0.get(column + 1)?,
		};
		match to.tabbed {
			true => to.pane(to.shown),
			false => to.pane(to.row_level_with(from.middle_of(row))),
		}
	}

	/// Moves the pane at `column` and `row` toward `side`.
	fn shift(&mut self, column: usize, row: usize, side: PaneSide) {
		let count = self.0[column].panes.len();
		match side {
			PaneSide::Up if row > 0 => {
				self.0[column].panes.swap(row, row - 1);
			}
			PaneSide::Down if row + 1 < count => {
				self.0[column].panes.swap(row, row + 1);
			}
			PaneSide::Up | PaneSide::Down => {}
			// alone, it joins the column there, which takes the room it had
			PaneSide::Left | PaneSide::Right if count == 1 => {
				let beside = match side {
					PaneSide::Left => column.checked_sub(1),
					_ => Some(column + 1).filter(|idx| *idx < self.0.len()),
				};
				if let Some(beside) = beside {
					let joining = self.0[column].clone();
					self.0[beside].width += joining.width;
					self.0[beside].panes.extend(joining.panes);
					self.0.remove(column);
				}
			}
			// else it leaves for one of its own, halving the room
			PaneSide::Left | PaneSide::Right => {
				let from = &mut self.0[column];
				let (pane, _) = from.panes.remove(row);
				from.shown = from.shown.min(from.panes.len() - 1);
				from.width /= 2.;
				let own = PaneColumn {
					width: from.width,
					tabbed: false,
					panes: vec![(pane, 1.)],
					shown: 0,
				};
				let idx = match side {
					PaneSide::Left => column,
					_ => column + 1,
				};
				self.0.insert(idx, own);
			}
		}
	}

	/// Moves the right or lower edge of the pane at `column` and `row` toward
	/// `side`, or of the last its left or upper one.
	fn resize(&mut self, column: usize, row: usize, side: PaneSide) {
		let forward = match side {
			PaneSide::Right | PaneSide::Down => true,
			PaneSide::Left | PaneSide::Up => false,
		};
		match side {
			PaneSide::Left | PaneSide::Right => {
				let shares =
					self.0.iter_mut().map(|column| &mut column.width).collect();
				Self::move_edge(shares, column, forward);
			}
			// tabs share one height
			PaneSide::Up | PaneSide::Down if self.0[column].tabbed => {}
			PaneSide::Up | PaneSide::Down => {
				let shares = self.0[column]
					.panes
					.iter_mut()
					.map(|(_, height)| height)
					.collect();
				Self::move_edge(shares, row, forward);
			}
		}
	}

	/// Moves the edge after the share at `idx`, or before the last one, a step
	/// `forward` or back, leaving neither side less than
	/// [`Pane::MIN_FRACTION`] of them all.
	fn move_edge(mut shares: Vec<&mut f32>, idx: usize, forward: bool) {
		let Some(before) =
			shares.len().checked_sub(2).map(|last| idx.min(last))
		else {
			return;
		};
		let whole = shares.iter().map(|share| **share).sum::<f32>();
		let least = whole * Pane::MIN_FRACTION;
		let step = whole * Self::RESIZE_STEP;
		let (grows, shrinks) = match forward {
			true => (before, before + 1),
			false => (before + 1, before),
		};
		let step = step.min(*shares[shrinks] - least).max(0.);
		*shares[grows] += step;
		*shares[shrinks] -= step;
	}

	/// Shows the tab `step` past the one `column` shows, wrapping, answering
	/// it. A stack has none.
	fn step_tab(&mut self, column: usize, step: i32) -> Option<Entity> {
		let column = &mut self.0[column];
		if !column.tabbed {
			return None;
		}
		column.shown = (column.shown as i32 + step)
			.rem_euclid(column.panes.len() as i32) as usize;
		column.pane(column.shown)
	}

	/// Takes out the pane at `column` and `row`, answering the one to focus in
	/// its place: the next of its column, else one beside it.
	fn close(&mut self, column: usize, row: usize) -> Option<Entity> {
		let beside = [PaneSide::Left, PaneSide::Right]
			.into_iter()
			.find_map(|side| self.beside(column, row, side));
		let left = &mut self.0[column];
		left.panes.remove(row);
		if left.shown > row || left.shown == left.panes.len() {
			left.shown = left.shown.saturating_sub(1);
		}
		let next = left.pane(row.min(left.panes.len().saturating_sub(1)));
		if left.panes.is_empty() {
			self.0.remove(column);
		}
		next.or(beside)
	}

	/// Puts the closed `pane` back where its `place` says: a tab among the
	/// tabs still there, else in a column of its own.
	fn reopen(&mut self, pane: Entity, place: Option<&Pane>) {
		let place = place.cloned().unwrap_or_default();
		let idx = (place.column as usize).min(self.0.len());
		match self.0.get_mut(idx) {
			Some(column) if place.tabbed && column.tabbed => {
				let row = (place.row as usize).min(column.panes.len());
				column.panes.insert(row, (pane, place.height));
				column.shown = row;
			}
			_ => self.0.insert(idx, PaneColumn {
				width: place.width,
				tabbed: place.tabbed,
				panes: vec![(pane, place.height)],
				shown: 0,
			}),
		}
	}

	/// Writes each pane its place, its column and row by rank.
	fn write(self, commands: &mut Commands) {
		for (idx, column) in self.0.into_iter().enumerate() {
			for (row, (pane, height)) in column.panes.into_iter().enumerate() {
				write(commands, pane, move |pane| {
					pane.column = idx as u32;
					pane.row = row as u32;
					pane.width = column.width;
					pane.height = height;
					pane.tabbed = column.tabbed;
					// a stack shows every pane, so none is the one shown
					pane.shown = column.tabbed && row == column.shown;
					pane.closed = false;
				});
			}
		}
	}
}
