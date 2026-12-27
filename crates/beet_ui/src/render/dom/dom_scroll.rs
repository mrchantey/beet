//! [`ScrollPosition`] kept with the document: an entity holding one scrolls
//! the element it paints as, and reads where its reader left it.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::math::IVec2;
use wasm_bindgen::JsCast;

/// The [`ScrollPosition`] an element was last left at, by its reader or the
/// world, so a change of the world's is told from the document's.
#[derive(Debug, Default, Component)]
pub(super) struct DomScrolled(ScrollPosition);

/// System: read each element's scroll into its [`ScrollPosition`], in CSS
/// pixels rather than cells, but for one the world has moved since, which is
/// still to be written. The browser's own anchoring is turned off, since what
/// holds a reader's place is the world's and both would move it.
pub(super) fn read_dom_scroll(
	mut scrolls: Query<(
		Entity,
		&DomNode,
		&mut ScrollPosition,
		Option<&mut DomScrolled>,
	)>,
	mut commands: Commands,
) {
	for (entity, node, mut scroll, last) in scrolls.iter_mut() {
		let Some(element) = node.element() else {
			continue;
		};
		if last
			.as_ref()
			.is_some_and(|last| last.0.offset != scroll.offset)
		{
			continue;
		}
		let read = position_of(element);
		scroll.set_if_neq(read);
		match last {
			Some(mut last) => last.0 = read,
			None => {
				element
					.unchecked_ref::<web_sys::HtmlElement>()
					.style()
					.set_property("overflow-anchor", "none")
					.ok();
				commands.entity(entity).insert(DomScrolled(read));
			}
		}
	}
}

/// System: scroll each element the world moved since it was read, the
/// document clamping it.
pub(super) fn write_dom_scroll(
	mut scrolls: Query<
		(&DomNode, &ScrollPosition, &mut DomScrolled),
		Changed<ScrollPosition>,
	>,
) {
	for (node, scroll, mut last) in scrolls.iter_mut() {
		if scroll.offset == last.0.offset {
			continue;
		}
		if let Some(element) = node.element() {
			element.set_scroll_left(scroll.offset.x);
			element.set_scroll_top(scroll.offset.y);
			last.0 = *scroll;
		}
	}
}

/// System: scrolls each [`ScrollToElement`] to the top of what scrolls it, once
/// painted.
pub(super) fn scroll_to_dom_element(
	asked: Populated<(Entity, &DomNode), With<ScrollToElement>>,
	mut commands: Commands,
) {
	for (entity, node) in asked.iter() {
		if let Some(element) = node.element() {
			element.scroll_into_view();
			commands.entity(entity).try_remove::<ScrollToElement>();
		}
	}
}

/// Where `element` is scrolled to and how far it goes. A position a browser
/// left within a pixel of its end is at its end, since it scrolls by
/// fractions and answers whole ones.
fn position_of(element: &web_sys::Element) -> ScrollPosition {
	let max = IVec2::new(
		(element.scroll_width() - element.client_width()).max(0),
		(element.scroll_height() - element.client_height()).max(0),
	);
	let settle = |offset: i32, max: i32| match max - offset <= 1 {
		true => max,
		false => offset,
	};
	ScrollPosition {
		offset: IVec2::new(
			settle(element.scroll_left(), max.x),
			settle(element.scroll_top(), max.y),
		),
		max,
	}
}
