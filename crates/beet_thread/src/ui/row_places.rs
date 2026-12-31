//! Where each row of a [`ThreadView`] sits, drawn or not, so the view draws
//! the ones about the screen alone.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::text_ext;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::ops::Range;

/// The part of a [`ThreadView`] a surface shows, in the surface's units, by
/// which the view chooses the rows it draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct RowScreen {
	/// The width a row is laid out in.
	pub width: u32,
	/// The height of what scrolls the view.
	pub height: u32,
	/// How far it is scrolled, `None` while it follows the tail.
	pub offset: Option<i32>,
	/// What a column and a line of text take.
	pub cell: UVec2,
	/// The space between two rows.
	pub gap: u32,
	/// The css pixels a unit is worth.
	pub unit_px: f32,
	/// Whether the newest row is the first.
	pub newest_first: bool,
}

impl RowScreen {
	/// The height a row holding `text` beneath `label_lines` is laid out near,
	/// its measure once it has been drawn being exact.
	pub fn estimate(&self, label_lines: usize, text: &str) -> u32 {
		let columns = (self.width / self.cell.x.max(1))
			.saturating_sub(Self::ROW_INSET)
			.max(1) as usize;
		let lines = text
			.lines()
			.map(|line| text_ext::display_width(line).div_ceil(columns).max(1))
			.sum::<usize>()
			.max(1);
		(label_lines + lines) as u32 * self.cell.y
	}

	/// The columns a row's padding and accent take of its width.
	const ROW_INSET: u32 = 8;
}

/// One row's place among a view's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RowPlace {
	/// Its height as last laid out, or as estimated until it is.
	pub height: u32,
	/// Whether it may hold something a user steps focus to.
	pub may_focus: bool,
}

/// What a view's children are, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowItem {
	/// A post's row.
	Row(PostId),
	/// The space of the rows between two that are drawn, which are not.
	Space(u32),
}

/// Every row a view would draw with nothing cut off, and how tall each is.
#[derive(Debug, Default)]
pub(super) struct RowPlaces {
	rows: BTreeMap<PostId, RowPlace>,
	/// Where the first row starts within what scrolls the view.
	pub origin: i32,
}

impl RowPlaces {
	/// How many rows there are.
	pub fn len(&self) -> usize { self.rows.len() }

	/// Place the row of `post`, replacing the place it had.
	pub fn insert(&mut self, post: PostId, place: RowPlace) {
		self.rows.insert(post, place);
	}

	/// Each post with a row, oldest first.
	pub fn posts(&self) -> impl Iterator<Item = PostId> + '_ {
		self.rows.keys().copied()
	}

	/// The height of the row of `post`.
	pub fn height(&self, post: PostId) -> Option<u32> {
		self.rows.get(&post).map(|place| place.height)
	}

	/// Hold the row of `post` to the `height` it was laid out at, answering
	/// whether it was placed at another.
	pub fn measure(&mut self, post: PostId, height: u32) -> bool {
		self.rows.get_mut(&post).is_some_and(|place| {
			core::mem::replace(&mut place.height, height) != height
		})
	}

	/// Each row in the order it is shown, with where it starts and ends.
	fn placed(
		&self,
		gap: u32,
		newest_first: bool,
	) -> impl Iterator<Item = (PostId, RowPlace, Range<i32>)> + '_ {
		let (oldest, newest) = match newest_first {
			false => (Some(self.rows.iter()), None),
			true => (None, Some(self.rows.iter().rev())),
		};
		let gap = gap as i32;
		let mut start = self.origin;
		oldest
			.into_iter()
			.flatten()
			.chain(newest.into_iter().flatten())
			.map(move |(post, place)| {
				let end = start + place.height as i32;
				let span = start..end;
				start = end + gap;
				(*post, *place, span)
			})
	}

	/// The first row at or beneath the top of `screen` and where it starts,
	/// `None` while the screen follows the tail.
	pub fn topmost(&self, screen: &RowScreen) -> Option<(PostId, i32)> {
		let top = screen.offset?;
		self.placed(screen.gap, screen.newest_first)
			.find(|(_, _, span)| span.end > top)
			.map(|(post, _, span)| (post, span.start))
	}

	/// Where the row of `post` starts.
	pub fn start(&self, screen: &RowScreen, post: PostId) -> Option<i32> {
		self.placed(screen.gap, screen.newest_first)
			.find(|(id, ..)| *id == post)
			.map(|(_, _, span)| span.start)
	}

	/// The posts whose rows `screen` is drawn with: those on it, a screen
	/// more each way so a scroll meets rows already laid out, whichever of
	/// `drawn` are within two, so a scroll back and forth draws nothing
	/// twice, and the next each way that focus may step to.
	pub fn near(
		&self,
		screen: &RowScreen,
		drawn: impl Fn(PostId) -> bool,
	) -> BTreeSet<PostId> {
		let height = screen.height.max(1) as i32;
		let top = screen.offset.unwrap_or_else(|| match screen.newest_first {
			true => self.origin,
			false => {
				let rows = self
					.rows
					.values()
					.map(|place| (place.height + screen.gap) as i32)
					.sum::<i32>();
				self.origin + rows - height
			}
		});
		let bottom = top + height;
		let is_within = |span: &Range<i32>, screens: i32| {
			span.end > top - height * screens
				&& span.start < bottom + height * screens
		};
		let mut near = BTreeSet::new();
		let mut focus_above = None;
		let mut focus_below = None;
		for (post, place, span) in self.placed(screen.gap, screen.newest_first)
		{
			if is_within(&span, 1) || (is_within(&span, 2) && drawn(post)) {
				near.insert(post);
			} else if place.may_focus && span.end <= top {
				focus_above = Some(post);
			} else if place.may_focus && focus_below.is_none() {
				focus_below = Some(post);
			}
		}
		near.extend(focus_above);
		near.extend(focus_below);
		near
	}

	/// The view's children where the rows of `drawn` are drawn, `gap` apart,
	/// the rest a space as tall as they are.
	pub fn items(
		&self,
		gap: u32,
		newest_first: bool,
		drawn: &BTreeSet<PostId>,
	) -> Vec<RowItem> {
		let mut items = Vec::new();
		let mut space = None::<Range<i32>>;
		for (post, _, span) in self.placed(gap, newest_first) {
			if drawn.contains(&post) {
				items.extend(
					space
						.take()
						.map(|space| RowItem::Space(space.len() as u32)),
				);
				items.push(RowItem::Row(post));
			} else {
				space = Some(match space {
					Some(space) => space.start..span.end,
					None => span,
				});
			}
		}
		items.extend(space.map(|space| RowItem::Space(space.len() as u32)));
		items
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn screen(offset: Option<i32>) -> RowScreen {
		RowScreen {
			width: 40,
			height: 10,
			offset,
			cell: UVec2::ONE,
			gap: 1,
			unit_px: 16.,
			newest_first: false,
		}
	}

	/// Rows of `heights`, those at `focus` ones focus may step to.
	fn places(heights: &[u32], focus: &[usize]) -> (RowPlaces, Vec<PostId>) {
		let mut places = RowPlaces::default();
		let posts = heights.iter().map(|_| PostId::now()).collect::<Vec<_>>();
		for (index, (post, height)) in posts.iter().zip(heights).enumerate() {
			places.insert(*post, RowPlace {
				height: *height,
				may_focus: focus.contains(&index),
			});
		}
		(places, posts)
	}

	fn indices(posts: &[PostId], near: &BTreeSet<PostId>) -> Vec<usize> {
		posts
			.iter()
			.enumerate()
			.filter(|(_, post)| near.contains(*post))
			.map(|(index, _)| index)
			.collect()
	}

	/// A row not yet drawn is as tall as its text wraps to, a wide character
	/// two columns and a pixel surface's line its glyph's own height.
	#[beet_core::test]
	fn estimates_by_the_cell() {
		let terminal = screen(None);
		terminal.estimate(1, &"word ".repeat(12)).xpect_eq(3);
		terminal.estimate(1, &"漢字".repeat(30)).xpect_eq(5);
		let window = RowScreen {
			width: 400,
			cell: UVec2::new(10, 20),
			..terminal
		};
		window.estimate(1, &"word ".repeat(12)).xpect_eq(60);
	}

	/// The rows a screen each way are drawn and no others, the tail's where
	/// it follows, and the spaces stand as tall as the rows they are for.
	#[beet_core::test]
	fn draws_a_screen_each_way() {
		// each four tall and one apart, so row `i` starts at `5 * i`
		let (places, posts) = places(&[4; 100], &[]);
		let near = places.near(&screen(Some(100)), |_| false);
		// 90..120 is in reach, and row 17 ends at 89
		indices(&posts, &near).xpect_eq((18..24).collect::<Vec<_>>());
		let items = places.items(1, false, &near);
		items.len().xpect_eq(8);
		// up to where row 18 less its gap starts, and from past row 23's
		items[0].xpect_eq(RowItem::Space(89));
		items[1].xpect_eq(RowItem::Row(posts[18]));
		items[7].xpect_eq(RowItem::Space(499 - 120));
		let near = places.near(&screen(None), |_| false);
		indices(&posts, &near).xpect_eq((96..100).collect::<Vec<_>>());
	}

	/// A row taller than the screen is drawn while any of it is near, and a
	/// row already drawn is kept for a screen longer than one is drawn at.
	#[beet_core::test]
	fn draws_very_different_heights() {
		let (places, posts) = places(&[4, 200, 4, 4, 4, 4, 4, 4], &[]);
		let near = |offset, drawn: bool| {
			indices(&posts, &places.near(&screen(Some(offset)), |_| drawn))
		};
		near(100, false).xpect_eq(vec![1]);
		near(190, false).xpect_eq(vec![1, 2]);
		near(190, true).xpect_eq(vec![1, 2, 3, 4]);
		near(0, false).xpect_eq(vec![0, 1]);
	}

	/// The next row each way that focus may step to is drawn however far, so
	/// a step finds it.
	#[beet_core::test]
	fn draws_the_next_focus_each_way() {
		let (places, posts) = places(&[4; 100], &[2, 3, 90, 91]);
		let near = places.near(&screen(Some(200)), |_| false);
		let near = indices(&posts, &near);
		(near[0], near[near.len() - 1]).xpect_eq((3, 90));
		// before the first, either side of the screen and after the last
		places
			.items(1, false, &near.iter().map(|i| posts[*i]).collect())
			.iter()
			.filter(|item| matches!(item, RowItem::Space(_)))
			.count()
			.xpect_eq(4);
	}

	/// The row at the top of the screen is the one part of which shows there,
	/// the first where what is above it does.
	#[beet_core::test]
	fn finds_the_topmost() {
		let (mut places, posts) = places(&[4, 20, 4], &[]);
		places.origin = 3;
		places
			.topmost(&screen(Some(0)))
			.unwrap()
			.xpect_eq((posts[0], 3));
		places
			.topmost(&screen(Some(20)))
			.unwrap()
			.xpect_eq((posts[1], 8));
		places.topmost(&screen(None)).xpect_none();
		places.measure(posts[0], 9).xpect_true();
		places
			.start(&screen(Some(20)), posts[1])
			.unwrap()
			.xpect_eq(13);
	}

	/// A line wraps at the width it is laid out in.
	#[beet_core::test]
	fn estimates_by_wrapping() {
		let screen = screen(None);
		screen.estimate(1, "short").xpect_eq(2);
		screen.estimate(1, &"a".repeat(33)).xpect_eq(3);
		screen.estimate(0, "one\n\ntwo").xpect_eq(3);
	}
}
