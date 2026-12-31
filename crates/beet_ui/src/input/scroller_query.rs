use crate::prelude::*;
use beet_core::prelude::*;

/// What scrolls an element: the innermost container at or around it with
/// somewhere to scroll, as it is drawn, so an element of a page is scrolled by
/// the surface it is shown on.
///
/// Read from what the last clamp recorded ([`ScrollPosition::max`]), so before
/// a first layout nothing scrolls anything.
#[derive(SystemParam)]
pub struct ScrollerQuery<'w, 's> {
	tree: RenderTreeQuery<'w, 's>,
	scrolls: Query<'w, 's, &'static mut ScrollPosition>,
}

impl ScrollerQuery<'_, '_> {
	/// What scrolls `entity` and where it is scrolled to.
	pub fn of(&self, entity: Entity) -> Option<(Entity, ScrollPosition)> {
		self.containers(entity).find(|(_, scroll)| scroll.max.y > 0)
	}

	/// Every container at or around `entity`, innermost first, those with
	/// nowhere to scroll included.
	pub fn containers(
		&self,
		entity: Entity,
	) -> impl Iterator<Item = (Entity, ScrollPosition)> + '_ {
		self.tree
			.iter_ancestors_inclusive(entity)
			.filter_map(|entity| {
				Some((entity, *self.scrolls.get(entity).ok()?))
			})
	}

	/// Scroll `scroller` to `offset` down its content, clamped as it is next
	/// laid out.
	pub fn scroll_to(&mut self, scroller: Entity, offset: i32) {
		if let Ok(mut scroll) = self.scrolls.get_mut(scroller)
			&& scroll.offset.y != offset
		{
			scroll.offset.y = offset;
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The innermost container that can scroll is the one, those about it with
	/// nowhere to go passed over.
	#[beet_core::test]
	fn finds_what_scrolls() {
		let mut world = World::new();
		let scrollable = ScrollPosition {
			offset: IVec2::ZERO,
			max: IVec2::new(0, 10),
		};
		let page = world.spawn(scrollable).id();
		let list = world.spawn((scrollable, ChildOf(page))).id();
		let fits = world.spawn((ScrollPosition::default(), ChildOf(list))).id();
		let row = world.spawn(ChildOf(fits)).id();
		world.with_state::<ScrollerQuery, _>(|mut scrollers| {
			scrollers.of(row).unwrap().0.xpect_eq(list);
			scrollers.of(page).unwrap().0.xpect_eq(page);
			scrollers.containers(row).count().xpect_eq(3);
			scrollers.scroll_to(list, 4);
			scrollers.of(row).unwrap().1.offset.y.xpect_eq(4);
		});
	}
}
