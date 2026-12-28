//! Where each pane sits, from the fields of all of them.
use super::*;
use crate::prelude::*;
use crate::style::material::geometry::OutlineWidthThin;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;

/// The panes of each [`Panes`] as they sit.
#[derive(SystemParam)]
pub struct PaneQuery<'w, 's> {
	containers: Query<'w, 's, Entity, With<Panes>>,
	children: Query<'w, 's, &'static Children>,
	panes: Query<'w, 's, &'static Pane>,
	tree: RenderTreeQuery<'w, 's>,
	surfaces: SurfaceQuery<'w, 's>,
	current: Query<'w, 's, (), With<CurrentPane>>,
	asked: Query<'w, 's, (), With<FocusPane>>,
	menus: Query<'w, 's, (), With<PaneMenu>>,
	elements: Query<'w, 's, (), With<Element>>,
	records: Query<'w, 's, &'static Record>,
	focusable: Query<'w, 's, (), With<Focusable>>,
}

/// A column of a [`Panes`] and the panes in it, top to bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneColumn {
	/// Its share of the width.
	pub width: f32,
	/// Whether it is tabs.
	pub tabbed: bool,
	/// Its panes, each with its share of the height.
	pub panes: Vec<(Entity, f32)>,
	/// Which of them its tabs show, of no meaning in a stack.
	pub shown: usize,
}

impl PaneColumn {
	/// The pane at `row`.
	pub(super) fn pane(&self, row: usize) -> Option<Entity> {
		self.panes.get(row).map(|(pane, _)| *pane)
	}

	/// How far down the column the middle of the pane at `row` is, of `1`. A
	/// tab fills it.
	pub(super) fn middle_of(&self, row: usize) -> f32 {
		if self.tabbed {
			return 0.5;
		}
		let heights = || self.panes.iter().map(|(_, height)| height);
		let above = heights().take(row).sum::<f32>();
		(above + self.panes[row].1 / 2.) / heights().sum::<f32>()
	}

	/// The row reaching `depth` down the stack, of `1`.
	pub(super) fn row_level_with(&self, depth: f32) -> usize {
		let heights = || self.panes.iter().map(|(_, height)| height);
		let depth = depth * heights().sum::<f32>();
		heights()
			.scan(0., |bottom, height| {
				*bottom += height;
				Some(*bottom)
			})
			.position(|bottom| depth < bottom)
			.unwrap_or(self.panes.len().saturating_sub(1))
	}
}

impl PaneQuery<'_, '_> {
	/// The fields of `pane`.
	pub fn get(&self, pane: Entity) -> Option<&Pane> {
		self.panes.get(pane).ok()
	}

	/// The pane around `entity`, itself where it is one.
	pub fn pane_of(&self, entity: Entity) -> Option<Entity> {
		self.tree
			.iter_ancestors_inclusive(entity)
			.find(|entity| self.panes.contains(*entity))
	}

	/// The [`Panes`] around `entity`, itself where it is one.
	fn container_around(&self, entity: Entity) -> Option<Entity> {
		self.tree
			.iter_ancestors_inclusive(entity)
			.find(|entity| self.containers.contains(*entity))
	}

	/// The record `pane` was listed from, and the row holding it: the pane's own
	/// or the nearest between it and its [`Panes`].
	pub fn record_of(&self, pane: Entity) -> Option<(Entity, &Record)> {
		self.tree
			.iter_ancestors_inclusive(pane)
			.take_while(|entity| !self.containers.contains(*entity))
			.find_map(|entity| Some((entity, self.records.get(entity).ok()?)))
	}

	/// The [`Panes`] around `entity`, itself where it is one, else the first of
	/// the page it is on.
	pub fn container_of(&self, entity: Entity) -> Option<Entity> {
		self.container_around(entity).or_else(|| {
			self.on_page_of(entity)
				.find(|entity| self.containers.contains(*entity))
		})
	}

	/// The first control of the [`PaneMenu`] of the page `entity` is on.
	pub(super) fn first_of_menu(&self, entity: Entity) -> Option<Entity> {
		self.on_page_of(entity)
			.find(|entity| self.menus.contains(*entity))
			.and_then(|menu| {
				self.tree
					.iter_descendants_inclusive(menu)
					.find(|entity| self.focusable.contains(*entity))
			})
	}

	/// Every entity of the page `entity` is on, the shallowest first.
	fn on_page_of(&self, entity: Entity) -> impl '_ + Iterator<Item = Entity> {
		self.tree
			.iter_descendants_inclusive(self.surfaces.page_of(entity))
	}

	/// The closed panes of `container`, in the order it holds them.
	pub fn closed(&self, container: Entity) -> Vec<Entity> {
		self.panes(container)
			.filter(|(_, pane)| pane.closed)
			.map(|(pane, _)| pane)
			.collect()
	}

	/// Where another pane of `container` opens: the last tab of the column the
	/// user is in where that is tabs, else a column of its own past the last.
	pub fn next_place(&self, container: Entity) -> Pane {
		let columns = self.columns(container);
		let current = self.acted_on(container).and_then(|pane| {
			columns.iter().position(|column| {
				column.panes.iter().any(|(other, _)| *other == pane)
			})
		});
		match current.map(|idx| (idx, &columns[idx])) {
			Some((idx, column)) if column.tabbed => Pane {
				column: idx as u32,
				row: column.panes.len() as u32,
				width: column.width,
				tabbed: true,
				..default()
			},
			_ => Pane {
				column: columns.len() as u32,
				// as wide as the rest are on average
				width: match columns.is_empty() {
					true => Pane::default().width,
					false => {
						columns.iter().map(|column| column.width).sum::<f32>()
							/ columns.len() as f32
					}
				},
				..default()
			},
		}
	}

	/// The pane an operation asked from `entity` acts on: the one around it,
	/// else of the [`Panes`] it is the one yet to be focused ([`FocusPane`]), ie
	/// by the key before in one frame, else the [`CurrentPane`], else the first.
	pub fn acted_on(&self, entity: Entity) -> Option<Entity> {
		self.pane_of(entity).or_else(|| {
			let panes = self
				.columns(self.container_of(entity)?)
				.into_iter()
				.flat_map(|column| column.panes)
				.map(|(pane, _)| pane)
				.collect::<Vec<_>>();
			panes
				.iter()
				.copied()
				.find(|pane| self.asked.contains(*pane))
				.or_else(|| {
					panes
						.iter()
						.copied()
						.find(|pane| self.current.contains(*pane))
				})
				.or_else(|| panes.first().copied())
		})
	}

	/// The panes of the [`Panes`] `entity` is in, else of its page's, yet to be
	/// focused, but for the one around it.
	pub(super) fn asked_beside(&self, entity: Entity) -> Vec<Entity> {
		// a page is walked only where one is
		if self.asked.is_empty() {
			return Vec::new();
		}
		let around = self.pane_of(entity);
		self.container_of(entity)
			.into_iter()
			.flat_map(|container| self.panes(container))
			.map(|(pane, _)| pane)
			.filter(|pane| Some(*pane) != around && self.asked.contains(*pane))
			.collect()
	}

	/// The panes of `container`, closed ones among them, in document order: its
	/// children, and those of whatever in it is no element, ie a list's rows.
	pub fn panes(
		&self,
		container: Entity,
	) -> impl '_ + Iterator<Item = (Entity, &Pane)> {
		let children_of = |entity: Entity| {
			self.children
				.get(entity)
				.into_iter()
				.flat_map(|children| children.iter().rev())
		};
		let mut unvisited = children_of(container).collect::<Vec<_>>();
		core::iter::from_fn(move || {
			while let Some(entity) = unvisited.pop() {
				if let Ok(pane) = self.panes.get(entity) {
					return Some((entity, pane));
				}
				if !self.elements.contains(entity) {
					unvisited.extend(children_of(entity));
				}
			}
			None
		})
	}

	/// The columns of `container`, left to right, a closed pane in none.
	pub fn columns(&self, container: Entity) -> Vec<PaneColumn> {
		let mut open = self
			.panes(container)
			.filter(|(_, pane)| !pane.closed)
			.collect::<Vec<_>>();
		// two panes given one place, ie on two devices, keep document order
		open.sort_by_key(|(_, pane)| (pane.column, pane.row));
		open.chunk_by(|(_, left), (_, right)| left.column == right.column)
			.map(|panes| PaneColumn {
				width: Self::share(panes[0].1.width),
				tabbed: panes[0].1.tabbed,
				panes: panes
					.iter()
					.map(|(entity, pane)| (*entity, Self::share(pane.height)))
					.collect(),
				shown: panes
					.iter()
					.position(|(_, pane)| pane.shown)
					.unwrap_or_default(),
			})
			.collect()
	}

	/// A share as laid out, whatever a record holds.
	fn share(share: f32) -> f32 {
		match share.is_finite() && share > 0. {
			true => share.clamp(0.001, 1000.),
			false => 1.,
		}
	}
}

/// System: gives each pane of a [`Panes`] one of whose panes moved the insets of
/// its place, and hides each closed and each tab not shown.
pub(super) fn place_panes(
	changed: Query<Entity, Changed<Pane>>,
	recounted: Query<Entity, (With<Panes>, Changed<Children>)>,
	panes: PaneQuery,
	mut styles: Query<&mut InlineTokens>,
	mut commands: Commands,
) -> Result {
	let moved = changed
		.iter()
		.filter_map(|pane| panes.container_around(pane))
		.chain(recounted.iter())
		.collect::<HashSet<_>>();
	for container in moved {
		let columns = panes.columns(container);
		let whole = columns.iter().map(|column| column.width).sum::<f32>();
		let mut placed = HashMap::<Entity, [f32; 4]>::default();
		let mut left = 0.;
		for column in &columns {
			let right = left + column.width / whole;
			let stack =
				column.panes.iter().map(|(_, height)| height).sum::<f32>();
			let mut top = 0.;
			for (idx, (pane, height)) in column.panes.iter().enumerate() {
				let bottom = top + height / stack;
				match column.tabbed {
					true if idx == column.shown => {
						placed.insert(*pane, [0., 1. - right, 0., left]);
					}
					true => {}
					false => {
						placed.insert(*pane, [
							top,
							1. - right,
							1. - bottom,
							left,
						]);
					}
				}
				top = bottom;
			}
			left = right;
		}
		for (pane, _) in panes.panes(container) {
			let mut style = styles.get(pane).cloned().unwrap_or_default();
			match placed.get(&pane) {
				Some([top, right, bottom, left]) => {
					let percent = |fraction: &f32| {
						Length::Percent((fraction * 100.).clamp(0., 100.))
					};
					style.remove(DisplayProp);
					style
						.insert_value(InsetTop, percent(top))?
						.insert_value(InsetRight, percent(right))?
						.insert_value(InsetBottom, percent(bottom))?
						.insert_value(InsetLeft, percent(left))?;
					// a line between it and the column before it
					match *left > 0. {
						true => {
							style.insert(BorderLeftWidth, OutlineWidthThin)?;
						}
						false => {
							style.remove(BorderLeftWidth);
						}
					}
				}
				None => {
					style.insert_value(DisplayProp, Display::None)?;
				}
			}
			match styles.get_mut(pane) {
				Ok(mut current) => {
					current.set_if_neq(style);
				}
				Err(_) => {
					commands.entity(pane).try_insert(style);
				}
			}
		}
	}
	OK
}
